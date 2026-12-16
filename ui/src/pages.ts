/** 페이지 범위 문자열 다루기. 규칙은 엔진의 `parse_page_range`와 같고, 최종 검증은 엔진이 한다. */

/** "1-3, 5, 8-" → 1부터 시작하는 페이지 번호(오름차순). 형식이 틀리면 null. 빈 문자열은 전체. */
export function parsePages(spec: string, total: number): number[] | null {
  if (spec.trim() === "") return Array.from({ length: total }, (_, i) => i + 1);
  const out = new Set<number>();
  for (const raw of spec.split(",")) {
    const part = raw.trim();
    if (part === "") continue;
    const m = /^(\d{1,9})$|^(\d{0,9})\s*-\s*(\d{0,9})$/.exec(part);
    if (!m) return null;
    const [, single, left, right] = m;
    const from = Number(single ?? (left || 1));
    const open = right === "";
    const to = open ? total : Number(single ?? right);
    if (from === 0) return null;
    // "5-"가 문서 끝보다 뒤에서 시작하면 오류가 아니라 빈 범위
    if (open && from > total) continue;
    if (from > to) return null;
    for (let p = from; p <= Math.min(to, total); p++) out.add(p);
  }
  return [...out].sort((a, b) => a - b);
}

/**
 * 저장할 범위 표기로 다듬는다. 전체면 빈 문자열.
 * "8-"처럼 열린 범위는 쪽수가 다른 파일에도 쓸 수 있으므로 그대로 둔다.
 */
export function normalizeRange(spec: string, total: number): string {
  const pages = parsePages(spec, total);
  if (pages === null) return spec.trim();
  if (pages.length === total) return "";
  return /-\s*(,|$)/.test(spec) ? spec.trim() : formatPages(pages);
}

/** 페이지 번호(오름차순) → "1-3, 5" */
export function formatPages(pages: readonly number[]): string {
  const parts: string[] = [];
  for (let i = 0; i < pages.length; ) {
    let j = i;
    while (j + 1 < pages.length && pages[j + 1] === pages[j] + 1) j++;
    parts.push(i === j ? `${pages[i]}` : `${pages[i]}-${pages[j]}`);
    i = j + 1;
  }
  return parts.join(", ");
}
