const NS = 'http://www.w3.org/2000/svg';
const geometry = {
  svg: ['viewBox', 'width', 'height', 'preserveAspectRatio'],
  g: [], path: ['d'], rect: ['x', 'y', 'width', 'height', 'rx', 'ry'],
  circle: ['cx', 'cy', 'r'], ellipse: ['cx', 'cy', 'rx', 'ry'],
  line: ['x1', 'y1', 'x2', 'y2'], polyline: ['points'], polygon: ['points'],
};
const common = ['fill', 'stroke', 'stroke-width', 'fill-rule', 'stroke-linecap', 'stroke-linejoin',
  'opacity', 'fill-opacity', 'stroke-opacity', 'transform'];
const number = /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/i;
const numberTokens = /[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?/gi;
const color = /^(?:#[0-9a-f]{3}|#[0-9a-f]{4}|#[0-9a-f]{6}|#[0-9a-f]{8}|none|currentColor|black|white|gray|grey|silver|red|blue|green|transparent)$/i;

function boundedNumber(value) {
  return number.test(value) && Math.abs(Number(value)) <= 100_000;
}

function boundedTokens(value, limit) {
  const tokens = value.match(numberTokens) ?? [];
  return tokens.length > 0 && tokens.length <= limit && tokens.every(boundedNumber);
}

function validValue(key, value) {
  switch (key) {
    case 'fill': case 'stroke': return color.test(value);
    case 'd': return /^[\s\d.,+\-eEMmZzLlHhVvCcSsQqTtAa]+$/.test(value) && boundedTokens(value, 2048);
    case 'transform': return /^(?:(?:matrix|translate|scale|rotate|skewX|skewY)\([\s\d.,+\-eE]+\)[\s,]*)+$/.test(value) &&
      boundedTokens(value, 96);
    case 'viewBox': {
      const values = value.split(/[\s,]+/);
      return values.length === 4 && values.every(boundedNumber) && Number(values[2]) > 0 && Number(values[3]) > 0;
    }
    case 'points': return /^[\s\d.,+\-eE]+$/.test(value) && boundedTokens(value, 2048);
    case 'fill-rule': return /^(nonzero|evenodd)$/.test(value);
    case 'stroke-linecap': return /^(butt|round|square)$/.test(value);
    case 'stroke-linejoin': return /^(miter|round|bevel)$/.test(value);
    case 'preserveAspectRatio': return /^(?:none|x(?:Min|Mid|Max)Y(?:Min|Mid|Max)(?: (?:meet|slice))?)$/.test(value);
    default: return boundedNumber(value);
  }
}

export function sanitizeSvg(source) {
  if (typeof source !== 'string' || source.length > 24_000 || /<!DOCTYPE|<!ENTITY/i.test(source)) {
    throw new Error('SVG 必须小于 24,000 字符，并使用基础矢量图形。');
  }
  const parsed = new DOMParser().parseFromString(source, 'image/svg+xml');
  const root = parsed.documentElement;
  if (root.localName !== 'svg' || parsed.querySelector('parsererror') ||
      Array.from(parsed.childNodes).some(node => node.nodeType === 7 || node.nodeType === 10)) {
    throw new Error('请粘贴完整的 <svg> 图形。');
  }
  let count = 0;
  function copy(input, depth) {
    const name = input.localName;
    if (++count > 240 || depth > 12 || !Object.hasOwn(geometry, name) ||
        (input.namespaceURI !== null && input.namespaceURI !== NS) || (name === 'svg' && depth > 0)) {
      throw new Error('SVG 含有不支持的元素，或图层过多。');
    }
    const output = document.createElementNS(NS, name);
    for (const attr of input.attributes) {
      const key = attr.name;
      const value = attr.value.trim();
      if (key === 'xmlns' && depth === 0) continue;
      if (key === 'id' && !attr.namespaceURI) continue;
      if (attr.namespaceURI || !(common.includes(key) || geometry[name].includes(key)) ||
          !validValue(key, value)) throw new Error('SVG 含有不支持的属性。请移除样式、脚本、引用和外链。');
      output.setAttribute(key, value);
    }
    for (const child of input.childNodes) {
      if (child.nodeType === 1) output.append(copy(child, depth + 1));
      else if (child.nodeType !== 8 && !(child.nodeType === 3 && !child.textContent.trim())) {
        throw new Error('SVG 仅支持基础图形。');
      }
    }
    return output;
  }
  const clean = copy(root, 0);
  if (!clean.hasAttribute('viewBox')) {
    const w = Number(clean.getAttribute('width'));
    const h = Number(clean.getAttribute('height'));
    if (!(w > 0 && h > 0)) throw new Error('SVG 需要 viewBox 或有效的宽高。');
    clean.setAttribute('viewBox', `0 0 ${w} ${h}`);
  }
  clean.removeAttribute('width');
  clean.removeAttribute('height');
  return new XMLSerializer().serializeToString(clean);
}
