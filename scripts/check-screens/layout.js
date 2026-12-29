/**
 * @file layout.js
 * @brief 열린 화면에서 잘린 글자 · 겹침 · 가로 넘침 · 번역되지 않은 문구 · 모자란 명암비 · 줄 앞 가운뎃점을 찾는 식(브라우저 안에서 실행)
 */
(() => {
  const isVisible = (el) => {
    const r = el.getBoundingClientRect();
    return r.width > 1 && r.height > 1 && getComputedStyle(el).visibility !== "hidden" && !el.closest(".sr-only");
  };
  const root = document.querySelector("dialog[open]") ?? document.body;
  const found = { clipped: [], spill: [], placeholder: [], untranslated: [], overlap: [], squeezed: [], contrast: [], orphan: [], leading: [] };
  // `light-dark`와 `color-mix`의 결과까지 읽도록 실제로 칠한 점의 색을 쓴다.
  const dot = Object.assign(document.createElement("canvas"), { width: 1, height: 1 }).getContext("2d", { willReadFrequently: true });
  const read = new Map();
  const rgba = (color) => {
    if (!read.has(color)) {
      dot.clearRect(0, 0, 1, 1);
      dot.fillStyle = color;
      dot.fillRect(0, 0, 1, 1);
      const [r, g, b, a] = dot.getImageData(0, 0, 1, 1).data;
      read.set(color, [r, g, b, a / 255]);
    }
    return read.get(color);
  };
  const over = ([r, g, b, a], under) => [r, g, b].map((v, i) => v * a + under[i] * (1 - a));
  const behind = (el) => {
    const layers = [];
    for (let box = el; box; box = box.parentElement) {
      const color = rgba(getComputedStyle(box).backgroundColor);
      layers.unshift(color);
      if (color[3] === 1) break;
    }
    return layers.reduce((under, color) => over(color, under), [255, 255, 255]);
  };
  const luminance = (rgb) => {
    const [r, g, b] = rgb.map((v) => v / 255).map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const ratio = (a, b) => {
    const [dark, light] = [luminance(a), luminance(b)].sort((x, y) => x - y);
    return (light + 0.05) / (dark + 0.05);
  };
  const all = [...root.querySelectorAll("*")].filter(isVisible);
  // 줄바꿈은 줄을 만드는 상자 단위로 본다.
  const lines = new Map();
  all.forEach((el) => {
    const own = [...el.childNodes].filter((n) => n.nodeType === Node.TEXT_NODE && n.textContent.trim());
    if (own.length === 0) return;
    const text = own.map((n) => n.textContent.trim()).join(" ");
    const label = text.slice(0, 70);
    const style = getComputedStyle(el);
    // 말줄임은 전체 글자를 `title`로 볼 수 있을 때만 허용한다.
    const cuts = !["visible", "auto", "scroll"].includes(style.overflowX) && style.display !== "inline";
    if (cuts && el.scrollWidth > el.clientWidth + 1 && !el.closest("[title]")) found.clipped.push(label);
    // 쓸 수 없는 단추와 입력 칸은 기준에서 빠진다.
    if (!el.closest(":disabled, [aria-disabled=true]")) {
      const under = behind(el);
      const value = ratio(over(rgba(style.color), under), under);
      const size = parseFloat(style.fontSize);
      if (value < (size >= 24 || (size >= 18.66 && Number(style.fontWeight) >= 700) ? 3 : 4.5)) found.contrast.push(`${value.toFixed(2)} ${label}`);
    }
    let block = el;
    while (block.parentElement && ["inline", "contents"].includes(getComputedStyle(block).display)) block = block.parentElement;
    lines.set(block, [...(lines.get(block) ?? []), ...own]);
    const range = document.createRange();
    own.forEach((node) => {
      range.selectNodeContents(node);
      const rects = [...range.getClientRects()].filter((r) => r.width > 0);
      const right = Math.max(...rects.map((r) => r.right));
      const left = Math.min(...rects.map((r) => r.left));
      let box = el;
      while (box && box !== document.documentElement) {
        const s = getComputedStyle(box);
        if (s.display !== "inline" && s.display !== "contents") {
          if (s.overflowX !== "visible") break;
          const r = box.getBoundingClientRect();
          if (right > r.right + 1.5 || left < r.left - 1.5) {
            found.spill.push(label);
            break;
          }
        }
        box = box.parentElement;
      }
      // 말줄임으로 잘린 글자는 화면 밖에 그려지지 않는다.
      if (right > innerWidth + 1 && !(cuts && el.closest("[title]"))) found.spill.push(label);
    });
    if (/\{\w+\}/.test(text)) found.placeholder.push(label);
    if (document.documentElement.lang !== "ko" && /[가-힣]/.test(text) && !el.closest("[lang=ko]:not(html)")) {
      found.untranslated.push(label);
    }
  });
  // 마지막 줄에 글자 하나만 남는 줄바꿈. 문장 부호는 글자로 세지 않는다.
  lines.forEach((nodes, block) => {
    const range = document.createRange();
    const glyphs = nodes.flatMap((node) =>
      Array.from(node.data, (char, i) => ({ char, i })).flatMap(({ char, i }) => {
        if (/[\s\p{P}]/u.test(char) || i >= node.length) return [];
        range.setStart(node, i);
        range.setEnd(node, i + 1);
        const [rect] = range.getClientRects();
        return rect?.width > 0 ? [rect] : [];
      }),
    );
    const lowest = Math.max(...glyphs.map((r) => r.top));
    if (glyphs.length > 1 && glyphs.filter((r) => r.top > lowest - r.height / 2).length === 1) {
      found.orphan.push(block.innerText.slice(-40));
    }
  });
  // 가운뎃점으로 이은 글은 줄이 바뀔 때 점이 앞 줄 끝에 남아야 한다.
  lines.forEach((nodes, block) => {
    const range = document.createRange();
    let previous = null;
    nodes.forEach((node) => {
      Array.from(node.data).forEach((char, i) => {
        if (/\s/u.test(char) || i >= node.length) return;
        range.setStart(node, i);
        range.setEnd(node, i + 1);
        const rect = [...range.getClientRects()].find((r) => r.width > 0);
        if (!rect) return;
        if (char === "·" && previous && rect.top > previous.top + previous.height / 2) found.leading.push(block.innerText.slice(0, 70));
        previous = rect;
      });
    });
  });
  // 배너의 색 바탕에서는 쓸 수 없는 단추도 글자(6:1)와 테두리(3:1)가 보여야 한다.
  [...root.querySelectorAll(".ak-banner button:is(:disabled, [aria-disabled=true])")].filter(isVisible).forEach((button) => {
    const under = behind(button.parentElement);
    const style = getComputedStyle(button);
    const text = ratio(over(rgba(style.color), under), under);
    const border = ratio(over(rgba(style.borderTopColor), under), under);
    if (text < 6 || border < 3) found.contrast.push(`쓸 수 없는 단추 글자 ${text.toFixed(2)} 테두리 ${border.toFixed(2)} ${button.innerText}`);
  });
  // 진행 막대의 채움과 바탕은 3:1 이상이어야 한다.
  [...root.querySelectorAll("progress.ak-progress")].filter(isVisible).forEach((bar) => {
    const probe = bar.parentElement.appendChild(Object.assign(document.createElement("i"), { style: "color: var(--a-accent)" }));
    const value = ratio(rgba(getComputedStyle(probe).color), behind(bar));
    probe.remove();
    if (value < 3) found.contrast.push(`${value.toFixed(2)} 진행 막대`);
  });
  // 자리가 모자라면 글자보다 아이콘이 먼저 줄어든다.
  [...root.querySelectorAll("svg[width]")].filter(isVisible).forEach((icon) => {
    if (icon.getBoundingClientRect().width < Number(icon.getAttribute("width")) - 1) {
      found.squeezed.push(icon.parentElement.innerText.slice(0, 40));
    }
  });
  [...root.querySelectorAll(".ak-row-btn")].filter(isVisible).forEach((row) => {
    const cols = [...row.querySelectorAll("[data-col]")].filter(isVisible).map((col) => {
      const range = document.createRange();
      range.selectNodeContents(col);
      const text = range.getBoundingClientRect();
      const box = col.getBoundingClientRect();
      const right = getComputedStyle(col).overflowX === "visible" ? text.right : Math.min(text.right, box.right);
      return { name: col.dataset.col, left: text.left, right, top: text.top, bottom: text.bottom };
    });
    cols.forEach((a, i) =>
      cols.slice(i + 1).forEach((b) => {
        if (a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1) {
          found.overlap.push(`${a.name}/${b.name} ${row.innerText.slice(0, 30)}`);
        }
      }),
    );
  });
  const overflow = (el) => (el ? Math.max(0, el.scrollWidth - el.clientWidth) : 0);
  const sideways = {
    page: overflow(document.documentElement),
    dialog: root.tagName === "DIALOG" ? overflow(root) : 0,
    detail: overflow(document.querySelector(".ak-detail-pane")),
  };
  return [
    ...Object.entries(found).flatMap(([kind, texts]) => [...new Set(texts)].map((text) => `${kind}: ${text}`)),
    ...Object.entries(sideways).filter(([, px]) => px > 0).map(([where, px]) => `sideways: ${where} ${px}px`),
  ];
})()
