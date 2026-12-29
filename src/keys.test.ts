/**
 * @file keys.test.ts
 * @brief 같은 부모 아래에 key가 겹치는 요소가 없는지 화면 코드 전체에서 확인
 *
 * key가 겹치면 React가 이전 요소를 찾지 못해 지우지 않고, 다시 그릴 때마다 같은 칸이 하나씩 쌓인다.
 */
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { test } from "node:test";
import ts from "typescript";

type Opening = ts.JsxOpeningElement | ts.JsxSelfClosingElement;

/** `조건 && <A />`나 `조건 ? <A /> : <B />`에서 그려질 수 있는 요소. `map`으로 만든 목록은 key를 따로 세므로 넣지 않는다. */
function shown(node: ts.Node): Opening[] {
  if (ts.isJsxSelfClosingElement(node)) return [node];
  if (ts.isJsxElement(node)) return [node.openingElement];
  if (ts.isJsxExpression(node)) return node.expression ? shown(node.expression) : [];
  if (ts.isParenthesizedExpression(node)) return shown(node.expression);
  if (ts.isBinaryExpression(node)) return shown(node.right);
  return ts.isConditionalExpression(node) ? [...shown(node.whenTrue), ...shown(node.whenFalse)] : [];
}

function keyOf(element: Opening, source: ts.SourceFile): string[] {
  return element.attributes.properties.flatMap((p) => (ts.isJsxAttribute(p) && p.name.getText(source) === "key" && p.initializer ? [p.initializer.getText(source)] : []));
}

/** 한 부모에서 두 자리 이상이 함께 쓰는 key. 한 자리의 두 갈래는 동시에 그려지지 않는다. */
function repeatedKeys(name: string, text: string): string[] {
  const source = ts.createSourceFile(name, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const visit = (node: ts.Node): string[] => {
    const keys = ts.isJsxElement(node) || ts.isJsxFragment(node) ? node.children.flatMap((child) => [...new Set(shown(child).flatMap((e) => keyOf(e, source)))]) : [];
    const inside: string[] = [];
    node.forEachChild((child) => void inside.push(...visit(child)));
    return [...keys.filter((key, at) => keys.indexOf(key) !== at).map((key) => `${name}: ${key}`), ...inside];
  };
  return visit(source);
}

test("siblings never share a key, so a panel cannot be drawn twice", () => {
  // 버전을 고르는 칸이 쌓이던 구조
  const stacked = "const a = <div>{open && <VersionSwitch key={app.id} />}<p />{linked && <WingetLink key={app.id} />}</div>;";
  assert.deepEqual(repeatedKeys("old.tsx", stacked), ["old.tsx: {app.id}"]);
  assert.deepEqual(repeatedKeys("either.tsx", "const a = <div>{open ? <A key={id} /> : <B key={id} />}</div>;"), []);

  const root = path.join(import.meta.dirname);
  const files = fs.readdirSync(root, { recursive: true, encoding: "utf8" }).filter((file) => file.endsWith(".tsx"));
  assert.ok(files.length > 20);
  assert.deepEqual(files.flatMap((file) => repeatedKeys(file, fs.readFileSync(path.join(root, file), "utf8"))), []);
});

test("the detail pane has one version picker, tied to the app and its repository", () => {
  const text = fs.readFileSync(path.join(import.meta.dirname, "components/DetailPane.tsx"), "utf8");
  assert.equal(text.split("<VersionSwitch").length - 1, 1);
  assert.match(text, /<VersionSwitch key=\{`version-\$\{releaseSource\}`\}/);
  assert.match(text, /releaseSource = \[app\.id, app\.github\?\.full_name, app\.github\?\.package\]/);
});
