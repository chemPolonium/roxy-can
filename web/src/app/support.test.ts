import { describe, expect, it } from "vitest";
import {
  appendSignalPoints,
  globalShortcutsBlocked,
  normalizeView,
  panelMeta,
  SIGNAL_CAP,
  SIGNAL_MIN_CAP,
  SIGNAL_POINT_BUDGET,
  signalDisplayCap,
  thinSignalPoints,
} from "./support";

describe("global shortcut context", () => {
  it("ignores fields, contenteditable and open overlays", () => {
    expect(globalShortcutsBlocked(null, false)).toBe(false);
    expect(
      globalShortcutsBlocked({ tagName: "DIV", isContentEditable: false }, false),
    ).toBe(false);
    expect(
      globalShortcutsBlocked({ tagName: "INPUT", isContentEditable: false }, false),
    ).toBe(true);
    expect(
      globalShortcutsBlocked({ tagName: "TEXTAREA", isContentEditable: false }, false),
    ).toBe(true);
    expect(
      globalShortcutsBlocked({ tagName: "SELECT", isContentEditable: false }, false),
    ).toBe(true);
    expect(
      globalShortcutsBlocked({ tagName: "DIV", isContentEditable: true }, false),
    ).toBe(true);
    expect(globalShortcutsBlocked(null, true)).toBe(true);
  });
});

describe("signal display budget", () => {
  it("shares the point budget across the selected lanes", () => {
    expect(signalDisplayCap(0)).toBe(SIGNAL_CAP);
    expect(signalDisplayCap(1)).toBe(SIGNAL_CAP);
    expect(signalDisplayCap(14)).toBe(SIGNAL_CAP);
    expect(signalDisplayCap(64)).toBe(SIGNAL_POINT_BUDGET / 64);
    expect(signalDisplayCap(10_000)).toBe(SIGNAL_MIN_CAP);
  });

  it("thins a delta to the passed cap and keeps the live edge", () => {
    const points: [number, number][] = Array.from(
      { length: 5_000 },
      (_, i) => [i, i % 7] as [number, number],
    );
    const out = thinSignalPoints(points, 2_000);
    expect(out.length).toBeLessThanOrEqual(2_000);
    expect(out[out.length - 1]).toEqual(points[points.length - 1]);
    expect(out[0][0]).toBeLessThan(8);
  });

  it("appends short deltas in place and thins once the cap is crossed", () => {
    const existing: [number, number][] = [
      [0, 1],
      [1, 2],
    ];
    const added: [number, number][] = [
      [2, 3],
      [3, 4],
    ];
    const appended = appendSignalPoints(existing, added, 100);
    expect(appended).toBe(existing);
    expect(appended).toEqual([
      [0, 1],
      [1, 2],
      [2, 3],
      [3, 4],
    ]);

    const long: [number, number][] = Array.from(
      { length: 10 },
      (_, i) => [i, i % 3] as [number, number],
    );
    const thinned = appendSignalPoints(long, [[10, 1]], 8);
    expect(thinned).not.toBe(long);
    expect(thinned.length).toBeLessThanOrEqual(8);
    expect(thinned[thinned.length - 1]).toEqual([10, 1]);
  });
});

describe("graphic instances in a saved view", () => {
  it("keeps valid ids and drops duplicate or invalid entries", () => {
    const view = normalizeView({
      graphicInstances: [
        { id: 1, name: "Graphic 1" },
        { id: 1, name: "duplicate" },
        { id: 0, name: "zero" },
        { id: 2.5, name: "fraction" },
        { id: 3, name: "" },
      ],
    });
    expect(view.graphicInstances).toEqual([
      { id: 1, name: "Graphic 1" },
      { id: 3, name: "Page 3" },
    ]);
  });

  it("normalizes per-instance windows and cursors independently", () => {
    const view = normalizeView({
      graphicViews: {
        "2": { windowS: 500, endS: 12.5 },
        "3": { windowS: "bad", endS: "bad" },
        "0": { windowS: 4 },
      },
      graphicCursors: {
        "2": [
          { id: 7, t: 1.5, label: "A" },
          { id: 8, t: "bad" },
          { id: 9, t: 2, label: "C" },
        ],
        "3": [],
        "-1": [{ id: 4, t: 3 }],
      },
    } as unknown as Parameters<typeof normalizeView>[0]);
    expect(view.graphicViews).toEqual({
      2: { windowS: 500, endS: 12.5 },
      3: { windowS: 30, endS: null },
    });
    expect(view.graphicCursors).toEqual({
      2: [
        { id: 7, t: 1.5, label: "A" },
        { id: 9, t: 2 },
      ],
    });
  });
});

describe("per-Graphic signal selection", () => {
  it("keeps each instance's chart and read keys separate and disjoint", () => {
    const view = normalizeView({
      graphicSeries: {
        "1": {
          chart: ["sig:can:0:100:false:Speed", "sig:can:0:100:false:Speed"],
          read: ["derived:d1", "sig:can:0:100:false:Speed"],
        },
        "2": { chart: ["sig:eth:0:Frame:Value"], read: [] },
        "0": { chart: ["sig:can:0:1:false:Bad"], read: [] },
      },
    });
    expect(view.graphicSeries).toEqual({
      1: {
        chart: ["sig:can:0:100:false:Speed"],
        read: ["derived:d1"],
      },
      2: { chart: ["sig:eth:0:Frame:Value"], read: [] },
    });
  });

  it("drops malformed entries instead of trusting them", () => {
    const view = normalizeView({
      graphicSeries: {
        "3": { chart: "not-an-array", read: [1, null, "", "derived:d2"] },
      },
    } as unknown as Parameters<typeof normalizeView>[0]);
    expect(view.graphicSeries).toEqual({
      3: { chart: [], read: ["derived:d2"] },
    });
  });
});

describe("extra Trace and Messages views", () => {
  it("keeps each instance's query, bus and filter", () => {
    const view = normalizeView({
      extraTraceViews: {
        "2": {
          query: "id:100",
          bus: "CAN1",
          filter: { kind: "group", op: "and", children: [] },
          columns: undefined,
        },
        "0": {
          query: "ignored",
          bus: "all",
          filter: { kind: "group", op: "and", children: [] },
          columns: undefined,
        },
      },
      extraMessageViews: {
        "3": {
          query: "engine",
          bus: "CAN2",
          filter: { kind: "group", op: "or", children: [] },
          columns: undefined,
        },
      },
    });
    expect(view.extraTraceViews?.[2].query).toBe("id:100");
    expect(view.extraTraceViews?.[2].bus).toBe("CAN1");
    expect(view.extraTraceViews?.[0]).toBeUndefined();
    expect(view.extraMessageViews?.[3].query).toBe("engine");
    expect(view.extraMessageViews?.[3].bus).toBe("CAN2");
  });
});

describe("extra Graphic views", () => {
  it("keeps per-instance signal search and Y modes", () => {
    const view = normalizeView({
      extraSignalViews: {
        "2": {
          query: "engine",
          filter: { kind: "group", op: "and", children: [] },
        },
      },
      extraGraphicYModes: {
        "2": { "sig:can:0:100:false:Speed": "dbc", bad: "nope" },
      },
    } as unknown as Parameters<typeof normalizeView>[0]);
    expect(view.extraSignalViews?.[2].query).toBe("engine");
    expect(view.extraGraphicYModes?.[2]).toEqual({
      "sig:can:0:100:false:Speed": "dbc",
    });
  });
});

describe("panel header counts", () => {
  it("uses one noun form for zero, one and many", () => {
    expect(panelMeta("message", 0)).toBe("0 messages");
    expect(panelMeta("message", 1)).toBe("1 message");
    expect(panelMeta("message", 9)).toBe("9 messages");
  });

  it("shows filtered totals as count / total with thousands separators", () => {
    expect(panelMeta("frame", 7076, 7076)).toBe("7,076 / 7,076 frames");
    expect(panelMeta("lane", 3, 8)).toBe("3 / 8 lanes");
    expect(panelMeta("bus", 2, undefined, "buses")).toBe("2 buses");
  });
});
