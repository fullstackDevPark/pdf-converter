/** 페이지 선택 창: 썸네일 격자와 범위 입력을 함께 쓴다. */

import { invoke } from "@tauri-apps/api/core";
import { $, el } from "./dom.ts";
import { formatPages, parsePages } from "./pages.ts";

export interface PickerTarget {
  path: string;
  name: string;
  password?: string;
  pages: number;
  /** 지금 범위. 비어 있으면 전체 */
  range: string;
}

/** 범위는 사용자가 쓴 그대로다 */
export interface PickerResult {
  range: string;
  applyToAll: boolean;
}

const THUMB_WIDTH = 240;
/** 한 번에 그릴 쪽수. 엔진이 요청마다 PDF를 한 번만 열도록 묶어 보낸다. */
const BATCH = 12;

/** 창을 열고 고른 범위를 돌려준다. 취소하면 null. */
export function pickPages(target: PickerTarget, canApplyToAll: boolean): Promise<PickerResult | null> {
  const dialog = $<HTMLDialogElement>("picker");
  const grid = $("picker-grid");
  const input = $<HTMLInputElement>("picker-range");
  const count = $("picker-count");
  const apply = $<HTMLButtonElement>("picker-apply");
  const applyAll = $<HTMLButtonElement>("picker-apply-all");

  let selected = new Set(parsePages(target.range, target.pages) ?? []);
  /** Shift+클릭 구간의 시작점 */
  let anchor = 1;
  let closed = false;
  const listeners = new AbortController();
  const on = { signal: listeners.signal };

  $("picker-title").textContent = target.name;
  applyAll.hidden = !canApplyToAll;

  const cells = Array.from({ length: target.pages }, (_, i) => {
    const cell = el("button", { class: "page-cell", type: "button", tabIndex: -1, ariaLabel: `${i + 1}쪽` }, el("div", { class: "page-thumb" }), el("span", {}, String(i + 1)));
    cell.dataset.page = String(i + 1);
    return cell;
  });
  grid.replaceChildren(...cells);
  grid.scrollTop = 0;

  const sorted = () => [...selected].sort((a, b) => a - b);

  /** 선택 상태를 격자와 버튼에 반영한다. 입력란은 사용자가 쓰는 중이면 건드리지 않는다. */
  function sync(fromInput = false) {
    cells.forEach((c, i) => (c.ariaPressed = String(selected.has(i + 1))));
    if (!fromInput) {
      input.value = selected.size === target.pages ? "" : formatPages(sorted());
      input.ariaInvalid = "false";
    }
    const invalid = input.ariaInvalid === "true";
    count.textContent = invalid ? "범위를 1-3, 5, 8-처럼 입력하세요" : `${target.pages}쪽 중 ${selected.size}쪽 선택`;
    count.classList.toggle("err", invalid);
    apply.disabled = invalid || selected.size === 0;
    // "8-"처럼 이 문서에는 맞는 쪽이 없어도 더 긴 다른 파일에는 적용할 수 있다
    applyAll.disabled = invalid || (selected.size === 0 && input.value.trim() === "");
  }

  // ── 격자 ──
  let current = 0;
  function focusCell(i: number) {
    cells[current].tabIndex = -1;
    current = Math.max(0, Math.min(cells.length - 1, i));
    cells[current].tabIndex = 0;
  }
  focusCell(0);

  grid.addEventListener(
    "click",
    (e) => {
      const cell = (e.target as Element).closest<HTMLElement>(".page-cell");
      if (!cell) return;
      const page = Number(cell.dataset.page);
      if (e.shiftKey) {
        // 구간 전체를 시작점과 같은 상태로 맞춘다
        const select = selected.has(anchor);
        for (let p = Math.min(anchor, page); p <= Math.max(anchor, page); p++) {
          if (select) selected.add(p);
          else selected.delete(p);
        }
      } else {
        if (!selected.delete(page)) selected.add(page);
        anchor = page;
      }
      focusCell(page - 1);
      cell.focus(); // WebKit은 버튼을 클릭해도 포커스를 주지 않는다
      sync();
    },
    on,
  );
  grid.addEventListener(
    "keydown",
    (e) => {
      const columns = getComputedStyle(grid).gridTemplateColumns.split(" ").length;
      const step = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: columns, ArrowUp: -columns, Home: -Infinity, End: Infinity }[e.key];
      if (step === undefined) return;
      e.preventDefault();
      focusCell(current + step);
      cells[current].focus();
    },
    on,
  );

  // ── 썸네일: 화면에 들어온 쪽만 묶어서 그린다 ──
  const visible = new Set<number>();
  const waiting = new Set<number>();
  const thumbOf = (page: number) => cells[page - 1].firstElementChild as HTMLElement;
  let loading = false;
  async function load() {
    if (loading) return;
    loading = true;
    while (waiting.size > 0 && !closed) {
      const batch = [...waiting].sort((a, b) => a - b).slice(0, BATCH);
      for (const p of batch) waiting.delete(p);
      try {
        const urls = await invoke<(string | null)[]>("render_thumbnails", { path: target.path, password: target.password ?? null, pages: batch.map((p) => p - 1), width: THUMB_WIDTH });
        if (closed) break;
        batch.forEach((p, i) => {
          if (urls[i] && visible.has(p)) thumbOf(p).style.backgroundImage = `url("${urls[i]}")`;
        });
      } catch {
        // 썸네일이 없어도 쪽 번호로 고를 수 있다
      }
    }
    loading = false;
  }
  const observer = new IntersectionObserver(
    (entries) => {
      for (const e of entries) {
        const page = Number((e.target as HTMLElement).dataset.page);
        if (e.isIntersecting) {
          visible.add(page);
          waiting.add(page);
        } else {
          // 긴 문서에서 이미지가 계속 쌓이지 않도록 멀어진 쪽은 비운다
          visible.delete(page);
          waiting.delete(page);
          thumbOf(page).style.backgroundImage = "";
        }
      }
      void load();
    },
    { root: grid, rootMargin: "800px" },
  );

  // ── 입력과 버튼 ──
  input.addEventListener(
    "input",
    () => {
      const pages = parsePages(input.value, target.pages);
      input.ariaInvalid = String(pages === null);
      if (pages) selected = new Set(pages);
      sync(true);
    },
    on,
  );
  const select = (pages: number[]) => () => {
    selected = new Set(pages);
    sync();
  };
  $("picker-all").addEventListener("click", select(cells.map((_, i) => i + 1)), on);
  $("picker-none").addEventListener("click", select([]), on);

  return new Promise((resolve) => {
    const finish = (applyToAll: boolean) => {
      if ((applyToAll ? applyAll : apply).disabled) return;
      // 직접 입력한 "8-" 같은 열린 범위는 쪽수가 다른 파일에도 맞도록 그대로 넘긴다
      const range = input.value.trim();
      dialog.close();
      resolve({ range, applyToAll });
    };
    apply.addEventListener("click", () => finish(false), on);
    applyAll.addEventListener("click", () => finish(true), on);
    input.addEventListener("keydown", (e) => e.key === "Enter" && !e.isComposing && finish(false), on);
    $("picker-cancel").addEventListener("click", () => dialog.close(), on);
    dialog.addEventListener(
      "close",
      () => {
        closed = true;
        listeners.abort();
        observer.disconnect();
        grid.replaceChildren();
        resolve(null); // 이미 적용했으면 아무 일도 하지 않는다
      },
      on,
    );
    sync();
    input.value = target.range;
    dialog.showModal();
    cells[0]?.focus();
    for (const c of cells) observer.observe(c);
  });
}
