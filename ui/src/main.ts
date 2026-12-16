import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";

type FormatId = "png" | "jpg" | "webp" | "docx" | "pptx" | "xlsx" | "csv" | "txt" | "markdown" | "html";

interface CmdError {
  kind: "password" | "cancelled" | "busy" | "other";
  message: string;
}

interface FileItem {
  id: number;
  path: string;
  name: string;
  pages?: number;
  password?: string;
  /** 입력 중인 암호 (화면을 다시 그려도 유지) */
  draft?: string;
  thumb?: string;
  status: "loading" | "ready" | "locked" | "working" | "done" | "error";
  message?: string;
  outputs: string[];
  warnings: string[];
  progress: number;
  stage?: string;
}

interface FileResult {
  input: string;
  outputs: string[];
  warnings: string[];
  error: CmdError | null;
}

const FORMATS: { group: string; items: { id: FormatId; label: string; note: string }[] }[] = [
  {
    group: "이미지",
    items: [
      { id: "png", label: "PNG", note: "페이지마다 이미지 한 장. 화질 손실이 없습니다." },
      { id: "jpg", label: "JPG", note: "페이지마다 이미지 한 장. 용량이 작습니다." },
      { id: "webp", label: "WebP", note: "페이지마다 이미지 한 장. 무손실 WebP로 저장합니다." },
    ],
  },
  {
    group: "문서",
    items: [
      { id: "docx", label: "Word", note: "편집하기 쉬운 흐름형 문서로 재구성합니다. 복잡한 배치는 원본과 다를 수 있습니다." },
      { id: "pptx", label: "PowerPoint", note: "페이지 한 장이 슬라이드 한 장이 됩니다." },
      { id: "xlsx", label: "Excel", note: "문서 안의 표를 찾아 표마다 시트로 저장합니다." },
      { id: "csv", label: "CSV", note: "문서 안의 표를 찾아 표마다 파일로 저장합니다." },
    ],
  },
  {
    group: "텍스트",
    items: [
      { id: "txt", label: "TXT", note: "본문 텍스트만 추출합니다." },
      { id: "markdown", label: "Markdown", note: "제목·표·이미지를 살린 Markdown 문서입니다." },
      { id: "html", label: "HTML", note: "이미지를 내장한 단일 HTML 파일입니다." },
    ],
  },
];

const IMAGE_FORMATS: FormatId[] = ["png", "jpg", "webp"];

const state = {
  files: [] as FileItem[],
  format: "docx" as FormatId,
  outputDir: null as string | null,
  busy: false,
  ocrAvailable: false,
  nextId: 1,
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

/** DOM 요소 생성 도우미 (문자열은 항상 textContent로 넣는다) */
function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> & { class?: string } = {},
  ...children: (Node | string | null | undefined)[]
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  const { class: className, ...rest } = props;
  if (className) node.className = className;
  Object.assign(node, rest);
  for (const c of children) {
    if (c != null) node.append(c);
  }
  return node;
}

function asError(e: unknown): CmdError {
  if (typeof e === "object" && e !== null && "message" in e) return e as CmdError;
  return { kind: "other", message: String(e) };
}

const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;

// ── 파일 목록 ────────────────────────────────────────────────

async function addFiles(paths: string[]) {
  const pdfs = paths.filter((p) => p.toLowerCase().endsWith(".pdf") && !state.files.some((f) => f.path === p));
  if (pdfs.length === 0) return;
  const items = pdfs.map<FileItem>((path) => ({
    id: state.nextId++,
    path,
    name: baseName(path),
    status: "loading",
    outputs: [],
    warnings: [],
    progress: 0,
  }));
  state.files.push(...items);
  render();
  await Promise.all(items.map((f) => inspect(f)));
}

async function inspect(file: FileItem) {
  try {
    const info = await invoke<{ pageCount: number }>("inspect_pdf", { path: file.path, password: file.password ?? null });
    file.pages = info.pageCount;
    file.status = "ready";
    file.message = undefined;
    render();
    try {
      file.thumb = await invoke<string>("render_thumbnail", { path: file.path, password: file.password ?? null, page: 0, width: 132 });
      render();
    } catch {
      // 미리보기는 없어도 된다
    }
  } catch (e) {
    const err = asError(e);
    if (err.kind === "password") {
      file.status = "locked";
      file.message = file.password ? "암호가 올바르지 않습니다" : "암호가 걸린 문서입니다";
      file.password = undefined;
    } else {
      file.status = "error";
      file.message = err.message;
    }
    render();
  }
}

function fileRow(file: FileItem): HTMLLIElement {
  const thumb = el("div", { class: "thumb" }, file.thumb ? null : file.status === "locked" ? "잠김" : "PDF");
  if (file.thumb) thumb.style.backgroundImage = `url("${file.thumb}")`;

  const main = el("div", { class: "file-main" }, el("div", { class: "file-name", title: file.path }, file.name));
  const side = el("div", { class: "file-side" });

  switch (file.status) {
    case "loading":
      main.append(el("div", { class: "file-meta" }, "여는 중…"));
      break;
    case "ready":
      main.append(el("div", { class: "file-meta" }, `${file.pages}쪽`));
      break;
    case "locked": {
      main.append(el("div", { class: "file-meta err" }, file.message ?? ""));
      const input = el("input", { type: "password", placeholder: "문서 암호", ariaLabel: `${file.name} 암호`, value: file.draft ?? "" });
      input.dataset.fileId = String(file.id);
      input.addEventListener("input", () => {
        file.draft = input.value;
      });
      const submit = () => {
        if (!input.value) return;
        file.password = input.value;
        file.draft = undefined;
        file.status = "loading";
        render();
        void inspect(file);
      };
      input.addEventListener("keydown", (e) => e.key === "Enter" && submit());
      const button = el("button", { class: "btn small" }, "확인");
      button.addEventListener("click", submit);
      main.append(el("div", { class: "pw" }, input, button));
      break;
    }
    case "working": {
      main.append(el("div", { class: "file-meta" }, `${file.stage ?? "준비"} 중… ${Math.round(file.progress * 100)}%`));
      const fill = el("div", { class: "bar-fill" });
      fill.style.width = `${file.progress * 100}%`;
      main.append(el("div", { class: "bar" }, fill));
      break;
    }
    case "done": {
      const count = file.outputs.length;
      main.append(el("div", { class: "file-meta ok" }, count > 1 ? `완료 · 파일 ${count}개` : count === 1 ? `완료 · ${baseName(file.outputs[0])}` : "완료 · 만든 파일 없음"));
      for (const w of file.warnings) main.append(el("div", { class: "file-warn" }, w));
      if (count > 0) {
        const show = el("button", { class: "btn small" }, "폴더에서 보기");
        show.addEventListener("click", () => void revealItemInDir(file.outputs[0]));
        side.append(show);
      }
      break;
    }
    case "error":
      main.append(el("div", { class: "file-meta err" }, file.message ?? "오류"));
      break;
  }

  if (!state.busy) {
    const remove = el("button", { class: "icon-btn", title: "목록에서 제거", ariaLabel: `${file.name} 제거` }, "×");
    remove.addEventListener("click", () => {
      state.files = state.files.filter((f) => f.id !== file.id);
      render();
    });
    side.append(remove);
  }
  return el("li", { class: "file" }, thumb, main, side);
}

// ── 형식과 옵션 ──────────────────────────────────────────────

function renderFormats() {
  const root = $("formats");
  root.replaceChildren(
    ...FORMATS.map((g) =>
      el(
        "div",
        { class: "format-group" },
        el("span", {}, g.group),
        el(
          "div",
          { class: "format-row" },
          ...g.items.map((f) => {
            const chip = el("button", { class: "chip", ariaPressed: String(state.format === f.id) }, f.label);
            chip.addEventListener("click", () => {
              state.format = f.id;
              render();
            });
            return chip;
          }),
        ),
      ),
    ),
  );
  const current = FORMATS.flatMap((g) => g.items).find((f) => f.id === state.format)!;
  $("format-note").textContent = current.note;
}

function renderOptions() {
  const isImage = IMAGE_FORMATS.includes(state.format);
  const pptxExact = state.format === "pptx" && $<HTMLSelectElement>("pptx-mode").value === "exact";
  const tags = new Set<string>();
  if (isImage) tags.add("image");
  else if (!pptxExact) tags.add("document");
  if (state.format === "jpg" || pptxExact) tags.add("jpg");
  if (state.format === "pptx") tags.add("pptx");
  if (pptxExact) tags.add("pptx-exact");
  for (const field of document.querySelectorAll<HTMLElement>(".field[data-for]")) {
    field.hidden = !field.dataset.for!.split(" ").some((t) => tags.has(t));
  }
  const badge = $("ocr-badge");
  badge.textContent = state.ocrAvailable ? "사용 가능" : "Tesseract 없음";
  badge.className = `badge ${state.ocrAvailable ? "on" : "off"}`;
}

// ── 변환 ─────────────────────────────────────────────────────

function convertible() {
  return state.files.filter((f) => f.status === "ready" || f.status === "done" || f.status === "error");
}

async function convert() {
  const targets = convertible().filter((f) => f.pages !== undefined);
  if (targets.length === 0 || state.busy) return;
  state.busy = true;
  for (const f of targets) {
    f.status = "working";
    f.progress = 0;
    f.stage = undefined;
    f.outputs = [];
    f.warnings = [];
    f.message = undefined;
  }
  render();

  const request = {
    files: targets.map((f) => ({ path: f.path, password: f.password ?? null })),
    format: state.format,
    options: {
      dpi: Number($<HTMLSelectElement>("dpi").value),
      jpegQuality: Number($<HTMLInputElement>("quality").value),
      pages: $<HTMLInputElement>("pages").value.trim() || null,
      ocr: $<HTMLSelectElement>("ocr").value,
      pptxMode: $<HTMLSelectElement>("pptx-mode").value,
    },
    outputDir: state.outputDir,
  };

  const unlisten = await listen<{ fileIndex: number; stage: string; current: number; total: number }>("convert-progress", (event) => {
    const p = event.payload;
    const file = targets[p.fileIndex];
    if (!file) return;
    // 이전 파일은 끝난 것으로 표시
    for (const prev of targets.slice(0, p.fileIndex)) prev.progress = 1;
    file.stage = p.stage;
    // 분석·OCR·렌더링은 처리한 쪽수 기준으로 95%까지, 저장은 마지막 5%
    const frac = p.total > 0 ? p.current / p.total : 0;
    file.progress = Math.max(file.progress, p.stage === "저장" ? 0.95 + 0.05 * frac : Math.min(0.95, frac * 0.95));
    render();
  });

  try {
    const results = await invoke<FileResult[]>("start_convert", { request });
    results.forEach((r, i) => {
      const f = targets[i];
      if (r.error) {
        f.status = r.error.kind === "cancelled" ? "ready" : "error";
        f.message = r.error.message;
      } else {
        f.status = "done";
        f.outputs = r.outputs;
        f.warnings = r.warnings;
      }
    });
  } catch (e) {
    const err = asError(e);
    for (const f of targets) {
      f.status = "error";
      f.message = err.message;
    }
  } finally {
    unlisten();
    state.busy = false;
    render();
  }
}

// ── 그리기 ───────────────────────────────────────────────────

function render() {
  const list = $("file-list");
  // 목록을 다시 그려도 입력 중이던 암호 칸의 포커스를 유지한다
  const active = document.activeElement;
  const focusedId = active instanceof HTMLInputElement ? active.dataset.fileId : undefined;
  list.replaceChildren(...state.files.map(fileRow));
  if (focusedId) list.querySelector<HTMLInputElement>(`input[data-file-id="${focusedId}"]`)?.focus();
  const hasFiles = state.files.length > 0;
  $("empty").hidden = hasFiles;
  $("drop").classList.toggle("has-files", hasFiles);
  $("clear-files").hidden = !hasFiles || state.busy;
  $<HTMLButtonElement>("add-files").disabled = state.busy;

  renderFormats();
  renderOptions();

  const n = convertible().length;
  const convertBtn = $<HTMLButtonElement>("convert");
  convertBtn.hidden = state.busy;
  convertBtn.disabled = n === 0;
  convertBtn.textContent = n > 1 ? `${n}개 파일 변환` : "변환";
  $("cancel").hidden = !state.busy;

  const working = state.files.filter((f) => f.status === "working");
  $("overall").hidden = !state.busy;
  if (state.busy && working.length > 0) {
    const avg = working.reduce((s, f) => s + f.progress, 0) / working.length;
    $("overall-bar").style.width = `${avg * 100}%`;
    $("overall-text").textContent = `변환 중… ${Math.round(avg * 100)}%`;
  }

  $("outdir-label").textContent = state.outputDir ?? "원본 파일과 같은 폴더";
  $("outdir-label").title = state.outputDir ?? "";
  $("reset-outdir").hidden = state.outputDir === null;
}

// ── 초기화 ───────────────────────────────────────────────────

async function pickFiles() {
  const selected = await open({ multiple: true, filters: [{ name: "PDF", extensions: ["pdf"] }] });
  if (selected === null) return;
  await addFiles(Array.isArray(selected) ? selected : [selected]);
}

async function init() {
  $("add-files").addEventListener("click", () => void pickFiles());
  $("browse").addEventListener("click", () => void pickFiles());
  $("clear-files").addEventListener("click", () => {
    state.files = [];
    render();
  });
  $("convert").addEventListener("click", () => void convert());
  $("cancel").addEventListener("click", () => void invoke("cancel_convert"));
  $("pptx-mode").addEventListener("change", render);
  $("quality").addEventListener("input", () => {
    $("quality-out").textContent = $<HTMLInputElement>("quality").value;
  });
  $("choose-outdir").addEventListener("click", async () => {
    const dir = await open({ directory: true });
    if (typeof dir === "string") {
      state.outputDir = dir;
      render();
    }
  });
  $("reset-outdir").addEventListener("click", () => {
    state.outputDir = null;
    render();
  });

  await getCurrentWindow().onDragDropEvent((event) => {
    const drop = $("drop");
    if (event.payload.type === "over" || event.payload.type === "enter") {
      drop.classList.add("over");
    } else {
      drop.classList.remove("over");
      if (event.payload.type === "drop" && !state.busy) void addFiles(event.payload.paths);
    }
  });

  try {
    const status = await invoke<{ ready: boolean; error: string | null; ocrAvailable: boolean }>("engine_status");
    state.ocrAvailable = status.ocrAvailable;
    if (!status.ready) {
      const banner = $("banner");
      banner.hidden = false;
      banner.textContent = `변환 엔진을 시작하지 못했습니다. ${status.error ?? ""}`;
    }
  } catch (e) {
    $("banner").hidden = false;
    $("banner").textContent = asError(e).message;
  }
  render();
}

void init();
