import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { $, el } from "./dom.ts";
import { normalizeRange, parsePages } from "./pages.ts";
import { pickPages } from "./picker.ts";
import { effectiveLangs, type FormatId, IMAGE_FORMATS, loadSettings, OCR_LANGS, resultKey, saveSettings, type Settings } from "./settings.ts";

interface CmdError {
  kind: "password" | "cancelled" | "busy" | "other";
  message: string;
}

interface FileItem {
  id: number;
  path: string;
  name: string;
  pages?: number;
  /** 변환할 페이지 범위. 비어 있으면 전체 */
  range: string;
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
  /** 마지막으로 끝낸 변환의 설정. 지금 설정과 같으면 다시 변환하지 않는다. */
  doneKey?: string;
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
      { id: "hwpx", label: "한글", note: "한글(HWPX)에서 편집하기 쉬운 흐름형 문서로 재구성합니다. 복잡한 배치는 원본과 다를 수 있습니다." },
      { id: "pdf", label: "검색 가능한 PDF", note: "스캔한 페이지에 보이지 않는 글자를 넣어 검색하고 복사할 수 있게 합니다. 원본 모양은 그대로입니다." },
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

const state = {
  files: [] as FileItem[],
  settings: loadSettings(),
  busy: false,
  ocrAvailable: false,
  /** 설치된 OCR 언어 */
  ocrInstalled: [] as string[],
  nextId: 1,
};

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
    range: "",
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
      const [thumb] = await invoke<(string | null)[]>("render_thumbnails", { path: file.path, password: file.password ?? null, pages: [0], width: 132 });
      file.thumb = thumb ?? undefined;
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

const pagesLabel = (file: FileItem) => (file.range ? `${file.range} (${file.pages}쪽 중 ${parsePages(file.range, file.pages!)?.length ?? 0}쪽)` : `전체 ${file.pages}쪽`);

async function choosePages(file: FileItem) {
  const opened = () => state.files.filter((f) => f.pages !== undefined);
  const result = await pickPages({ path: file.path, name: file.name, password: file.password, pages: file.pages!, range: file.range }, opened().length > 1);
  if (!result) return;
  const skipped: string[] = [];
  for (const f of result.applyToAll ? opened() : [file]) {
    const n = parsePages(result.range, f.pages!)?.length ?? 0;
    // 쪽수가 모자라 고를 페이지가 없는 파일은 원래 범위를 그대로 둔다
    if (n === 0) skipped.push(f.name);
    else f.range = normalizeRange(result.range, f.pages!);
  }
  showNotice(skipped.length > 0 ? `쪽수가 모자라 범위를 적용하지 못한 파일: ${skipped.join(", ")}` : null);
  render();
  // 목록을 새로 그리면서 잃은 포커스를 되돌린다
  $("file-list").querySelector<HTMLElement>(`[data-pick-id="${file.id}"]`)?.focus();
}

function showNotice(message: string | null) {
  $("notice").hidden = message === null;
  $("notice").textContent = message ?? "";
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
      main.append(el("div", { class: "file-meta" }, pagesLabel(file)));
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

  if (file.range && (file.status === "done" || file.status === "error")) main.append(el("div", { class: "file-meta" }, pagesLabel(file)));
  if (!state.busy && (file.pages ?? 0) > 1) {
    const pick = el("button", { class: "btn small", title: pagesLabel(file) }, "페이지 선택");
    pick.dataset.pickId = String(file.id);
    pick.addEventListener("click", () => void choosePages(file));
    side.prepend(pick);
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
            const chip = el("button", { class: "chip", ariaPressed: String(state.settings.format === f.id) }, f.label);
            chip.addEventListener("click", () => {
              update({ format: f.id });
            });
            return chip;
          }),
        ),
      ),
    ),
  );
  const current = FORMATS.flatMap((g) => g.items).find((f) => f.id === state.settings.format)!;
  $("format-note").textContent = current.id === "pdf" && !state.ocrAvailable ? "이 형식을 쓰려면 Tesseract를 설치해야 합니다." : current.note;
}

function renderOptions() {
  const s = state.settings;
  $<HTMLSelectElement>("dpi").value = String(s.dpi);
  $<HTMLInputElement>("quality").value = String(s.jpegQuality);
  $("quality-out").textContent = String(s.jpegQuality);
  $<HTMLSelectElement>("pptx-mode").value = s.pptxMode;
  $<HTMLSelectElement>("ocr").value = s.ocr;

  const isImage = IMAGE_FORMATS.includes(s.format);
  const pptxExact = s.format === "pptx" && s.pptxMode === "exact";
  const tags = new Set<string>();
  if (isImage) tags.add("image");
  else if (!pptxExact && s.format !== "pdf") tags.add("document");
  if (s.format === "jpg" || pptxExact) tags.add("jpg");
  if (s.format === "pptx") tags.add("pptx");
  if (pptxExact) tags.add("pptx-exact");
  for (const field of document.querySelectorAll<HTMLElement>(".field[data-for]")) {
    field.hidden = !field.dataset.for!.split(" ").some((t) => tags.has(t));
  }
  const badge = $("ocr-badge");
  badge.textContent = state.ocrAvailable ? "사용 가능" : "Tesseract 없음";
  badge.className = `badge ${state.ocrAvailable ? "on" : "off"}`;
  renderOcrLangs(((tags.has("document") && s.ocr !== "off") || s.format === "pdf") && state.ocrAvailable);
}

function renderOcrLangs(visible: boolean) {
  const field = $("ocr-langs");
  field.hidden = !visible;
  if (!visible) return;
  const active = currentLangs();
  const missing = OCR_LANGS.filter((l) => state.settings.ocrLangs.includes(l.id) && !state.ocrInstalled.includes(l.id));
  const note = $("ocr-lang-note");
  note.hidden = missing.length === 0;
  note.textContent = `${missing.map((l) => l.label).join(", ")} 데이터가 설치되어 있지 않아 표시된 언어로만 인식합니다.`;
  for (const lang of OCR_LANGS) {
    const box = $<HTMLInputElement>(`lang-${lang.id}`);
    const installed = state.ocrInstalled.includes(lang.id);
    box.checked = active.includes(lang.id);
    // 언어는 최소 하나가 필요하므로 마지막 하나는 끌 수 없다
    box.disabled = !installed || (box.checked && active.length === 1);
    box.parentElement!.title = installed ? "" : "이 언어의 Tesseract 데이터가 설치되어 있지 않습니다";
  }
}

const currentLangs = () => effectiveLangs(state.settings.ocrLangs, state.ocrInstalled);

/** 설정을 바꾸고 저장한 뒤 화면을 다시 그린다. */
function update(patch: Partial<Settings>) {
  Object.assign(state.settings, patch);
  saveSettings(state.settings);
  render();
}

// ── 변환 ─────────────────────────────────────────────────────

/** 지금 설정으로 이 파일을 변환한 결과를 나타내는 키 */
const currentKey = (file: FileItem) => JSON.stringify([resultKey(state.settings, currentLangs()), file.range]);

/** 변환 버튼을 누르면 처리할 파일. 같은 설정으로 이미 끝낸 파일은 빼고, 남은 것이 없으면 끝낸 파일을 다시 변환한다. */
function convertTargets(): { files: FileItem[]; again: boolean } {
  const opened = state.files.filter((f) => f.pages !== undefined);
  const pending = opened.filter((f) => f.status === "ready" || f.status === "error" || (f.status === "done" && f.doneKey !== currentKey(f)));
  if (pending.length > 0) return { files: pending, again: false };
  const done = opened.filter((f) => f.status === "done");
  return { files: done, again: done.length > 0 };
}

async function convert() {
  const targets = convertTargets().files;
  if (targets.length === 0 || state.busy) return;
  state.busy = true;
  const keys = targets.map(currentKey);
  const s = state.settings;
  showNotice(null);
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
    files: targets.map((f) => ({ path: f.path, password: f.password ?? null, pages: f.range || null })),
    format: s.format,
    options: {
      dpi: s.dpi,
      jpegQuality: s.jpegQuality,
      ocr: s.ocr,
      ocrLang: currentLangs().join("+"),
      pptxMode: s.pptxMode,
    },
    outputDir: s.outputDir,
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
        f.doneKey = keys[i];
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

  const { files: targets, again } = convertTargets();
  const n = targets.length;
  const convertBtn = $<HTMLButtonElement>("convert");
  convertBtn.hidden = state.busy;
  convertBtn.disabled = n === 0;
  convertBtn.textContent = again ? "다시 변환" : n > 1 || (n > 0 && n < state.files.length) ? `${n}개 파일 변환` : "변환";
  $("cancel").hidden = !state.busy;

  const working = state.files.filter((f) => f.status === "working");
  $("overall").hidden = !state.busy;
  if (state.busy && working.length > 0) {
    const avg = working.reduce((s, f) => s + f.progress, 0) / working.length;
    $("overall-bar").style.width = `${avg * 100}%`;
    $("overall-text").textContent = `변환 중… ${Math.round(avg * 100)}%`;
  }

  $("outdir-label").textContent = state.settings.outputDir ?? "원본 파일과 같은 폴더";
  $("outdir-label").title = state.settings.outputDir ?? "";
  $("reset-outdir").hidden = state.settings.outputDir === null;
  // 변환 중에 설정이 바뀌면 화면과 실제 작업이 어긋나므로 잠근다
  $<HTMLFieldSetElement>("settings").disabled = state.busy;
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
  $("pptx-mode").addEventListener("change", () => update({ pptxMode: $<HTMLSelectElement>("pptx-mode").value as Settings["pptxMode"] }));
  $("dpi").addEventListener("change", () => update({ dpi: Number($<HTMLSelectElement>("dpi").value) }));
  // 끄는 동안에는 숫자만 바꾸고, 놓을 때 저장한다
  $("quality").addEventListener("input", () => {
    $("quality-out").textContent = $<HTMLInputElement>("quality").value;
  });
  $("quality").addEventListener("change", () => update({ jpegQuality: Number($<HTMLInputElement>("quality").value) }));
  $("ocr").addEventListener("change", () => update({ ocr: $<HTMLSelectElement>("ocr").value as Settings["ocr"] }));
  $("ocr-lang-list").replaceChildren(
    ...OCR_LANGS.map((lang) => {
      const box = el("input", { type: "checkbox", id: `lang-${lang.id}` });
      box.addEventListener("change", () => {
        const active = new Set(currentLangs());
        if (box.checked) active.add(lang.id);
        else active.delete(lang.id);
        // 지금 설치되지 않은 언어의 선택은 지우지 않고 남겨 둔다
        for (const id of state.settings.ocrLangs) if (!state.ocrInstalled.includes(id)) active.add(id);
        update({ ocrLangs: OCR_LANGS.map((l) => l.id).filter((id) => active.has(id)) });
      });
      return el("label", { class: "check" }, box, lang.label);
    }),
  );
  $("choose-outdir").addEventListener("click", async () => {
    const dir = await open({ directory: true });
    if (typeof dir === "string") {
      update({ outputDir: dir });
    }
  });
  $("reset-outdir").addEventListener("click", () => update({ outputDir: null }));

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
    const status = await invoke<{ ready: boolean; error: string | null; ocrAvailable: boolean; ocrLangs: string[] }>("engine_status");
    state.ocrAvailable = status.ocrAvailable;
    state.ocrInstalled = status.ocrLangs;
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
