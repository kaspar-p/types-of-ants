import { expect, Locator } from "@playwright/test";

/**
 * Several things on a page are each their own element, set apart by layout, never one run of
 * text joined by a separator, see CLAUDE.md. Each locator is one element, and every two are at
 * least a few pixels apart, side by side or one above the other.
 */
export async function expectApart(...things: Locator[]) {
  const boxes = [];
  for (const thing of things) {
    await expect(thing).toHaveCount(1);
    const box = await thing.boundingBox();
    expect(box).not.toBeNull();
    boxes.push(box!);
  }
  for (let i = 0; i < boxes.length; i++) {
    for (let j = i + 1; j < boxes.length; j++) {
      const [a, b] = [boxes[i], boxes[j]];
      const across = Math.max(b.x - (a.x + a.width), a.x - (b.x + b.width));
      const down = Math.max(b.y - (a.y + a.height), a.y - (b.y + b.height));
      expect(Math.max(across, down)).toBeGreaterThanOrEqual(4);
    }
  }
}
