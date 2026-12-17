// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Handwritten signature capture, Ramer-Douglas-Peucker point decimation,
// quadratic Bezier smoothing, and compact Kindle-compatible SVG Path export.

import { MAX_SVG_COMMANDS, MAX_SVG_PATH_BYTES } from './schema-v2.mjs';

function perpendicularDistance(pt, lineStart, lineEnd) {
  const dx = lineEnd.x - lineStart.x;
  const dy = lineEnd.y - lineStart.y;
  const lenSq = dx * dx + dy * dy;
  if (lenSq === 0) {
    return Math.hypot(pt.x - lineStart.x, pt.y - lineStart.y);
  }
  const t = ((pt.x - lineStart.x) * dx + (pt.y - lineStart.y) * dy) / lenSq;
  const projX = lineStart.x + t * dx;
  const projY = lineStart.y + t * dy;
  return Math.hypot(pt.x - projX, pt.y - projY);
}

/**
 * Ramer-Douglas-Peucker polyline decimation (笔迹抽稀).
 */
export function simplifyPoints(points, epsilon = 1.8) {
  if (!Array.isArray(points) || points.length <= 2) {
    return Array.isArray(points) ? points.slice() : [];
  }
  let maxDist = 0;
  let splitIndex = 0;
  const first = points[0];
  const last = points[points.length - 1];

  for (let i = 1; i < points.length - 1; i += 1) {
    const dist = perpendicularDistance(points[i], first, last);
    if (dist > maxDist) {
      maxDist = dist;
      splitIndex = i;
    }
  }

  if (maxDist > epsilon) {
    const left = simplifyPoints(points.slice(0, splitIndex + 1), epsilon);
    const right = simplifyPoints(points.slice(splitIndex), epsilon);
    return left.slice(0, -1).concat(right);
  }
  return [first, last];
}

function fmt(n, precision = 1) {
  const factor = 10 ** precision;
  const rounded = Math.round(n * factor) / factor;
  return Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(precision).replace(/0+$/, '').replace(/\.$/, '');
}

/**
 * Convert a single stroke (array of {x, y}) into a smooth quadratic Bezier SVG path segment.
 */
export function smoothStrokeToPath(points, { precision = 1 } = {}) {
  if (!Array.isArray(points) || points.length === 0) return '';
  if (points.length === 1) {
    const p = points[0];
    return `M ${fmt(p.x, precision)} ${fmt(p.y, precision)} L ${fmt(p.x + 0.5, precision)} ${fmt(p.y + 0.5, precision)}`;
  }
  if (points.length === 2) {
    const [a, b] = points;
    return `M ${fmt(a.x, precision)} ${fmt(a.y, precision)} L ${fmt(b.x, precision)} ${fmt(b.y, precision)}`;
  }

  const parts = [`M ${fmt(points[0].x, precision)} ${fmt(points[0].y, precision)}`];
  for (let i = 1; i < points.length - 1; i += 1) {
    const curr = points[i];
    const next = points[i + 1];
    const midX = (curr.x + next.x) / 2;
    const midY = (curr.y + next.y) / 2;
    parts.push(`Q ${fmt(curr.x, precision)} ${fmt(curr.y, precision)} ${fmt(midX, precision)} ${fmt(midY, precision)}`);
  }
  const tail = points[points.length - 1];
  parts.push(`L ${fmt(tail.x, precision)} ${fmt(tail.y, precision)}`);
  return parts.join(' ');
}

function computeStrokesBounds(strokes) {
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  let totalPoints = 0;

  for (const stroke of strokes) {
    for (const pt of stroke) {
      if (pt.x < minX) minX = pt.x;
      if (pt.y < minY) minY = pt.y;
      if (pt.x > maxX) maxX = pt.x;
      if (pt.y > maxY) maxY = pt.y;
      totalPoints += 1;
    }
  }
  if (totalPoints === 0) return null;
  return {
    minX,
    minY,
    maxX,
    maxY,
    width: Math.max(1, maxX - minX),
    height: Math.max(1, maxY - minY),
    totalPoints,
  };
}

/**
 * Convert multi-stroke signature data into a compact, normalized, Kindle-safe SVG Path string.
 * Automatically adjusts decimation epsilon if needed to stay within MAX_SVG_COMMANDS (256)
 * and MAX_SVG_PATH_BYTES (4096).
 */
export function strokesToSvgPath(strokes, options = {}) {
  const {
    epsilon = 2.0,
    padding = 8,
    targetSize = 240,
    precision = 1,
    maxCommands = MAX_SVG_COMMANDS,
    maxBytes = MAX_SVG_PATH_BYTES,
  } = options;

  const nonEmpty = (strokes || []).filter((s) => Array.isArray(s) && s.length > 0);
  const bounds = computeStrokesBounds(nonEmpty);
  if (!bounds) {
    return {
      path: '',
      viewBox: { width: 100, height: 60 },
      pointCount: 0,
      simplifiedCount: 0,
      commandCount: 0,
      aspectRatio: 100 / 60,
    };
  }

  const maxSpan = Math.max(bounds.width, bounds.height, 1);
  const scale = (targetSize - padding * 2) / maxSpan;
  const viewW = Math.max(24, Math.round(bounds.width * scale + padding * 2));
  const viewH = Math.max(24, Math.round(bounds.height * scale + padding * 2));

  const normalized = nonEmpty.map((stroke) =>
    stroke.map((pt) => ({
      x: (pt.x - bounds.minX) * scale + padding,
      y: (pt.y - bounds.minY) * scale + padding,
    })),
  );

  let currentEpsilon = epsilon;
  let path = '';
  let simplifiedCount = 0;
  let commandCount = 0;

  for (let pass = 0; pass < 8; pass += 1) {
    const simplified = normalized.map((stroke) => simplifyPoints(stroke, currentEpsilon));
    simplifiedCount = simplified.reduce((acc, s) => acc + s.length, 0);
    path = simplified.map((s) => smoothStrokeToPath(s, { precision })).filter(Boolean).join(' ');
    commandCount = (path.match(/[MQL]/g) || []).length;
    if (commandCount <= maxCommands && path.length <= maxBytes) {
      break;
    }
    currentEpsilon *= 1.65;
  }

  return {
    path,
    viewBox: { width: viewW, height: viewH },
    pointCount: bounds.totalPoints,
    simplifiedCount,
    commandCount,
    aspectRatio: viewW / viewH,
  };
}

/**
 * Interactive browser signature pad controller bound to an HTMLCanvasElement.
 */
export function createSignaturePad(canvas, { onChange = null, strokeWidth = 2.6, strokeColor = '#111111' } = {}) {
  const ctx = canvas.getContext('2d');
  const strokes = [];
  let activeStroke = null;

  const getPoint = (evt) => {
    const rect = canvas.getBoundingClientRect();
    const scaleX = canvas.width / Math.max(1, rect.width);
    const scaleY = canvas.height / Math.max(1, rect.height);
    return {
      x: (evt.clientX - rect.left) * scaleX,
      y: (evt.clientY - rect.top) * scaleY,
    };
  };

  const redraw = () => {
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    // Subtle paper baseline guide
    ctx.save();
    ctx.strokeStyle = 'rgba(0,0,0,0.12)';
    ctx.setLineDash([4, 4]);
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(14, canvas.height * 0.72);
    ctx.lineTo(canvas.width - 14, canvas.height * 0.72);
    ctx.stroke();
    ctx.restore();

    ctx.save();
    ctx.strokeStyle = strokeColor;
    ctx.lineWidth = strokeWidth;
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    for (const stroke of strokes) {
      if (stroke.length === 0) continue;
      ctx.beginPath();
      ctx.moveTo(stroke[0].x, stroke[0].y);
      if (stroke.length === 1) {
        ctx.lineTo(stroke[0].x + 0.5, stroke[0].y + 0.5);
      } else {
        for (let i = 1; i < stroke.length - 1; i += 1) {
          const midX = (stroke[i].x + stroke[i + 1].x) / 2;
          const midY = (stroke[i].y + stroke[i + 1].y) / 2;
          ctx.quadraticCurveTo(stroke[i].x, stroke[i].y, midX, midY);
        }
        const tail = stroke[stroke.length - 1];
        ctx.lineTo(tail.x, tail.y);
      }
      ctx.stroke();
    }
    ctx.restore();
  };

  const emit = () => {
    if (typeof onChange === 'function') {
      onChange(strokesToSvgPath(strokes));
    }
  };

  const onDown = (evt) => {
    evt.preventDefault();
    canvas.setPointerCapture?.(evt.pointerId);
    activeStroke = [getPoint(evt)];
    strokes.push(activeStroke);
    redraw();
  };

  const onMove = (evt) => {
    if (!activeStroke) return;
    evt.preventDefault();
    const pt = getPoint(evt);
    const prev = activeStroke[activeStroke.length - 1];
    if (Math.hypot(pt.x - prev.x, pt.y - prev.y) >= 1.5) {
      activeStroke.push(pt);
      redraw();
    }
  };

  const onUp = (evt) => {
    if (!activeStroke) return;
    evt.preventDefault();
    activeStroke = null;
    redraw();
    emit();
  };

  canvas.addEventListener('pointerdown', onDown);
  canvas.addEventListener('pointermove', onMove);
  canvas.addEventListener('pointerup', onUp);
  canvas.addEventListener('pointercancel', onUp);
  redraw();

  return {
    getStrokes: () => strokes.map((s) => s.slice()),
    exportSignature: (opts) => strokesToSvgPath(strokes, opts),
    undoStroke() {
      if (strokes.length > 0) {
        strokes.pop();
        redraw();
        emit();
      }
    },
    clear() {
      strokes.length = 0;
      activeStroke = null;
      redraw();
      emit();
    },
    destroy() {
      canvas.removeEventListener('pointerdown', onDown);
      canvas.removeEventListener('pointermove', onMove);
      canvas.removeEventListener('pointerup', onUp);
      canvas.removeEventListener('pointercancel', onUp);
    },
  };
}
