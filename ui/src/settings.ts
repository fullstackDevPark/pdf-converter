/** 앱을 다시 열어도 유지되는 설정. 암호와 페이지 범위는 문서마다 다르므로 저장하지 않는다. */

export const FORMAT_IDS = ["png", "jpg", "webp", "docx", "hwpx", "pdf", "pptx", "xlsx", "csv", "txt", "markdown", "html"] as const;
export type FormatId = (typeof FORMAT_IDS)[number];

export const IMAGE_FORMATS: readonly FormatId[] = ["png", "jpg", "webp"];

/** 화면에서 고를 수 있는 OCR 언어 (앞에 있는 언어를 우선 인식) */
export const OCR_LANGS = [
  { id: "kor", label: "한국어" },
  { id: "eng", label: "영어" },
  { id: "jpn", label: "일본어" },
  { id: "chi_sim", label: "중국어 간체" },
  { id: "chi_tra", label: "중국어 번체" },
] as const;

const DPIS = [72, 150, 300, 600] as const;
const PPTX_MODES = ["editable", "exact"] as const;
const OCR_MODES = ["auto", "force", "off"] as const;

export interface Settings {
  format: FormatId;
  dpi: number;
  jpegQuality: number;
  pptxMode: (typeof PPTX_MODES)[number];
  ocr: (typeof OCR_MODES)[number];
  ocrLangs: string[];
  /** null이면 원본 파일과 같은 폴더 */
  outputDir: string | null;
}

const defaults = (): Settings => ({
  format: "docx",
  dpi: 150,
  jpegQuality: 90,
  pptxMode: "editable",
  ocr: "auto",
  ocrLangs: ["kor", "eng"],
  outputDir: null,
});

const oneOf = <T>(value: unknown, allowed: readonly T[], fallback: T): T => (allowed.includes(value as T) ? (value as T) : fallback);

/** 저장된 문자열을 검증해 설정으로 바꾼다. 잘못된 값은 항목별로 기본값을 쓴다. */
export function parseSettings(json: string | null): Settings {
  const d = defaults();
  let raw: Record<string, unknown> = {};
  try {
    const parsed: unknown = JSON.parse(json ?? "{}");
    if (typeof parsed === "object" && parsed !== null) raw = parsed as Record<string, unknown>;
  } catch {
    // 손상된 값은 무시한다
  }
  const q = raw.jpegQuality;
  const langs = Array.isArray(raw.ocrLangs) ? OCR_LANGS.map((l) => l.id).filter((id) => (raw.ocrLangs as unknown[]).includes(id)) : [];
  return {
    format: oneOf(raw.format, FORMAT_IDS, d.format),
    dpi: oneOf<number>(raw.dpi, DPIS, d.dpi),
    jpegQuality: typeof q === "number" && Number.isInteger(q) && q >= 30 && q <= 100 ? q : d.jpegQuality,
    pptxMode: oneOf(raw.pptxMode, PPTX_MODES, d.pptxMode),
    ocr: oneOf(raw.ocr, OCR_MODES, d.ocr),
    ocrLangs: langs.length > 0 ? langs : d.ocrLangs,
    outputDir: typeof raw.outputDir === "string" && raw.outputDir ? raw.outputDir : null,
  };
}

/** 고른 언어 중 설치된 것. 하나도 없으면 설치된 언어 하나, 그것도 모르면 고른 그대로. */
export function effectiveLangs(selected: string[], installed: string[]): string[] {
  const usable = selected.filter((l) => installed.includes(l));
  if (usable.length > 0) return usable;
  const first = OCR_LANGS.find((l) => installed.includes(l.id));
  return first ? [first.id] : selected;
}

/** 결과물에 영향을 주는 설정만 모은 값. 같으면 다시 변환해도 같은 파일이 나온다. */
export function resultKey(s: Settings, langs: string[]): string {
  const parts: unknown[] = [s.format, s.outputDir];
  const exact = s.format === "pptx" && s.pptxMode === "exact";
  if (s.format === "pptx") parts.push(s.pptxMode);
  if (IMAGE_FORMATS.includes(s.format) || exact) {
    parts.push(s.dpi);
    if (s.format === "jpg" || exact) parts.push(s.jpegQuality);
  } else if (s.format === "pdf") {
    parts.push(langs);
  } else {
    parts.push(s.ocr);
    if (s.ocr !== "off") parts.push(langs);
  }
  return JSON.stringify(parts);
}

const KEY = "settings";

export function loadSettings(): Settings {
  try {
    return parseSettings(localStorage.getItem(KEY));
  } catch {
    return defaults();
  }
}

export function saveSettings(s: Settings) {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    // 저장하지 못해도 이번 실행에는 영향이 없다
  }
}
