import assert from "node:assert/strict";
import { test } from "node:test";
import { effectiveLangs, parseSettings, resultKey } from "./settings.ts";

test("손상되거나 잘못된 값은 기본값으로 돌린다", () => {
  assert.equal(parseSettings("{broken").format, "docx");
  assert.equal(parseSettings("null").dpi, 150);
  const s = parseSettings(JSON.stringify({ format: "exe", dpi: 9999, jpegQuality: "x", ocrLangs: ["../evil"], outputDir: 3 }));
  assert.deepEqual(s, parseSettings(null));
});

test("올바른 값은 그대로 되살린다", () => {
  const s = { ...parseSettings(null), format: "jpg" as const, dpi: 300, jpegQuality: 70, ocrLangs: ["eng", "jpn"], outputDir: "/tmp/결과" };
  assert.deepEqual(parseSettings(JSON.stringify(s)), s);
});

test("설치된 언어만 쓰고 최소 하나는 남긴다", () => {
  assert.deepEqual(effectiveLangs(["kor", "eng"], ["eng", "fra"]), ["eng"]);
  assert.deepEqual(effectiveLangs(["jpn"], ["eng", "kor"]), ["kor"]);
  assert.deepEqual(effectiveLangs(["kor"], []), ["kor"]);
});

test("결과와 무관한 설정은 키를 바꾸지 않는다", () => {
  const s = parseSettings(null);
  const key = resultKey(s, ["kor"]);
  assert.equal(resultKey({ ...s, dpi: 300, jpegQuality: 50 }, ["kor"]), key);
  assert.notEqual(resultKey(s, ["eng"]), key);
  assert.notEqual(resultKey({ ...s, format: "png" }, ["kor"]), key);
  // 검색 가능한 PDF는 OCR 모드와 상관없이 늘 스캔한 페이지를 인식한다
  const pdf = { ...s, format: "pdf" as const };
  assert.equal(resultKey({ ...pdf, ocr: "off" }, ["kor"]), resultKey(pdf, ["kor"]));
  assert.notEqual(resultKey(pdf, ["eng"]), resultKey(pdf, ["kor"]));
  assert.notEqual(resultKey({ ...s, outputDir: "/x" }, ["kor"]), key);
});
