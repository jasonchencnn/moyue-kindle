import assert from 'node:assert/strict';
import test from 'node:test';
import { WIDTH, HEIGHT, MIN_HIT, initialTheme, normalizeTheme, freshHit, setRect, overlappingHits } from './theme-model.mjs';

const normalize = input => normalizeTheme(input, svg => `safe:${svg}`);

test('stock example survives round trip with all four boards and dynamic slots', () => {
  const theme = initialTheme();
  assert.deepEqual(normalize(JSON.parse(JSON.stringify(theme))), theme);
  assert.deepEqual(Object.keys(theme.pages), ['home', 'library', 'reader', 'settings']);
});

test('geometry clamps at the board edges and leaves independent hitboxes unchanged', () => {
  const item = initialTheme().pages.home.reading[2];
  const originalHit = structuredClone(item.hit);
  setRect(item, 'x', -100);
  setRect(item, 'y', HEIGHT);
  setRect(item, 'w', WIDTH + 100);
  setRect(item, 'h', 0);
  assert.deepEqual([item.x, item.y, item.w, item.h], [0, 604, 480, 1]);
  assert.deepEqual(item.hit, originalHit);
  setRect(item.hit, 'w', 2, true);
  assert.equal(item.hit.w, MIN_HIT);
  const hit = freshHit({ x: 479, y: 639, w: 1, h: 1 }, 'reader');
  assert.deepEqual(hit, { x: 456, y: 616, w: 24, h: 24, target: 'reader' });
});

test('rejects malformed geometry, duplicate ids, invocations and missing device components', () => {
  const cases = [
    theme => { theme.pages.home.reading[0].x = -1; },
    theme => { theme.pages.home.reading.push(theme.pages.home.reading[0]); },
    theme => { theme.pages.home.reading[2].hit.target = 'shell'; },
    theme => { theme.pages.home.reading[2].hit.w = MIN_HIT - 1; },
    theme => { theme.pages.home.reading.splice(1, 1); },
    theme => { theme.pages.home.reading[1].slot = 'reader-body'; },
    theme => { theme.pages.home.reading = null; },
    theme => { theme.version = 2; },
  ];
  for (const mutate of cases) {
    const theme = initialTheme();
    mutate(theme);
    assert.throws(() => normalize(theme), Error);
  }
});

test('validates SVG both at import and export and retains the semantic action', () => {
  const theme = initialTheme();
  const button = theme.pages.home.reading[2];
  button.kind = 'svg';
  button.asset = '<svg />';
  button.script = 'ignored';
  const result = normalize(theme).pages.home.reading[2];
  assert.equal(result.asset, 'safe:<svg />');
  assert.deepEqual(result.hit, button.hit);
  assert.equal(Object.hasOwn(result, 'script'), false);
});

test('only overlapping rectangles with distinct actions are ambiguous', () => {
  const a = { id: 'a', hit: { x: 0, y: 0, w: 30, h: 30, target: 'home' } };
  const b = { id: 'b', hit: { x: 30, y: 0, w: 30, h: 30, target: 'settings' } };
  assert.equal(overlappingHits([a, b]).size, 0);
  b.hit.x = 29;
  assert.deepEqual(overlappingHits([a, b]), new Set(['a', 'b']));
  b.hit.target = 'home';
  assert.equal(overlappingHits([a, b]).size, 0);
});
