/**
 * @file test-dom.mjs
 * @brief 화면 구성 요소를 브라우저 없이 실제 React로 그려 보는 시험용 최소 DOM과 `.tsx` 읽기
 *
 * 요소를 만들고 옮기고 지우는 것과 이벤트 전달만 흉내 낸다. 모양과 크기, 초점은 `scripts/check-screens`가 실제 브라우저에서 확인한다.
 */
import fs from "node:fs";
import { registerHooks } from "node:module";
import { fileURLToPath } from "node:url";
import ts from "typescript";

registerHooks({
  load(url, context, next) {
    const module = (source) => ({ format: "module", source, shortCircuit: true });
    const read = () => fs.readFileSync(fileURLToPath(url), "utf8");
    if (url.endsWith(".json") && url.startsWith("file:")) return module(`export default ${read()}`);
    if (!url.endsWith(".tsx")) return next(url, context);
    const { outputText } = ts.transpileModule(read(), { compilerOptions: { jsx: ts.JsxEmit.ReactJSX, module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } });
    return module(outputText);
  },
});

class Node extends EventTarget {
  constructor(nodeType, nodeName) {
    super();
    Object.assign(this, { nodeType, nodeName, childNodes: [], parentNode: null, ownerDocument: globalThis.document });
  }
  get firstChild() {
    return this.childNodes[0] ?? null;
  }
  get lastChild() {
    return this.childNodes.at(-1) ?? null;
  }
  get nextSibling() {
    return this.parentNode?.childNodes[this.parentNode.childNodes.indexOf(this) + 1] ?? null;
  }
  insertBefore(child, before) {
    child.parentNode?.removeChild(child);
    this.childNodes.splice(before ? this.childNodes.indexOf(before) : this.childNodes.length, 0, child);
    child.parentNode = this;
    return child;
  }
  appendChild(child) {
    return this.insertBefore(child, null);
  }
  removeChild(child) {
    this.childNodes.splice(this.childNodes.indexOf(child), 1);
    child.parentNode = null;
    return child;
  }
  get textContent() {
    return this.nodeType === 3 ? this.nodeValue : this.childNodes.map((child) => child.textContent).join("");
  }
  set textContent(text) {
    this.childNodes.forEach((child) => (child.parentNode = null));
    this.childNodes = [];
    if (text) this.appendChild(document.createTextNode(text));
  }
  /** `data-testid`가 같은 요소를 모두 찾는다. */
  all(testId) {
    return this.childNodes.flatMap((child) => [...(child.attributes?.["data-testid"] === testId ? [child] : []), ...child.all(testId)]);
  }
}

class Element extends Node {
  constructor(tag) {
    super(1, tag.toUpperCase());
    Object.assign(this, { tagName: tag.toUpperCase(), namespaceURI: "http://www.w3.org/1999/xhtml", attributes: {}, style: { setProperty() {} }, open: false });
  }
  setAttribute(name, value) {
    this.attributes[name] = String(value);
  }
  removeAttribute(name) {
    delete this.attributes[name];
  }
  get options() {
    return this.childNodes.flatMap((child) => (child.tagName === "OPTION" ? [child] : (child.options ?? [])));
  }
  showModal() {
    this.open = true;
  }
  close() {
    this.open = false;
  }
  focus() {}
}

const page = new Node(9, "#document");
Object.assign(page, {
  documentElement: new Element("html"),
  body: new Element("body"),
  activeElement: null,
  createElement: (tag) => new Element(tag),
  createTextNode: (text) => Object.assign(new Node(3, "#text"), { nodeValue: text }),
  defaultView: globalThis,
});
Object.assign(globalThis, { window: globalThis, document: page, location: { search: "?lang=en" }, HTMLIFrameElement: class {}, IS_REACT_ACT_ENVIRONMENT: true });

/** 그릴 곳. React는 이벤트를 이 요소에서 받는다. */
export function createRootElement() {
  const root = document.createElement("div");
  root.ownerDocument = document;
  return root;
}

/** 사용자가 고르거나 누른 것을 React가 붙인 이벤트로 전한다. */
export function fire(root, target, type, value) {
  if (value !== undefined) target.options.forEach((option) => (option.selected = option.attributes.value === value));
  if (value !== undefined) target.value = value;
  const event = new Event(type, { bubbles: true });
  Object.defineProperty(event, "target", { value: target });
  root.dispatchEvent(event);
}
