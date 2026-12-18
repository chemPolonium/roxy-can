import { describe, expect, it } from "vitest";
import { rebuildBins, updateBins } from "./components/SignalChart";

describe("signal chart bin cache", () => {
  it("drops a trimmed prefix in bulk and still matches a fresh rebuild", () => {
    const step = 0.1;
    const oldPoints: [number, number][] = Array.from(
      { length: 2_000 },
      (_, i) => [i * 0.01, Math.sin(i / 10)] as [number, number],
    );
    const cache = rebuildBins(oldPoints, step);
    const nextPoints: [number, number][] = [
      ...oldPoints.slice(1_000),
      [20, 5],
      [20.05, -2],
    ];
    const updated = updateBins(cache, nextPoints, step);
    expect(updated.bins).toEqual(rebuildBins(nextPoints, step).bins);
    expect(updated.firstT).toBe(10);
    expect(updated.lastT).toBe(20.05);
  });

  it("rebuilds when a zoom changes the bucket step", () => {
    const points: [number, number][] = [
      [0, 1],
      [0.05, 4],
      [0.12, 2],
    ];
    const cache = rebuildBins(points, 0.1);
    const rebuilt = updateBins(cache, points, 0.02);
    expect(rebuilt.step).toBe(0.02);
    expect(rebuilt.bins).toEqual(rebuildBins(points, 0.02).bins);
  });
});
