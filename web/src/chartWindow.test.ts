import { describe, expect, it } from "vitest";
import { chartSpanS, MAX_CHART_WINDOW_S } from "./chartWindow";

describe("chartWindow", () => {
  it("covers the earliest and latest plotted samples", () => {
    expect(
      chartSpanS([
        { points: [[10, 1], [20, 2]] },
        { points: [[5, 3], [12, 4]] },
      ]),
    ).toBe(15);
  });

  it("has no span without a usable pair", () => {
    expect(chartSpanS([])).toBeNull();
    expect(chartSpanS([{ points: [] }])).toBeNull();
    expect(chartSpanS([{ points: [[4, 1]] }])).toBeNull();
  });

  it("allows an hour of signal history", () => {
    expect(MAX_CHART_WINDOW_S).toBe(3_600);
  });
});
