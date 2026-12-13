import { describe, expect, it } from "vitest";
import {
  conditionEvents,
  resolveDerivedSources,
  validateDerivedExpression,
  type DerivedReference,
} from "./derived";
import type { SignalSeries } from "./types";

const refs: DerivedReference[] = [
  { key: "0:256:EngineSpeed", name: "EngineSpeed", bus: "CAN1" },
  { key: "1:512:EngineSpeed", name: "EngineSpeed", bus: "CAN2" },
  { key: "derived:avg", name: "SpeedAvg", bus: "derived" },
];

describe("global derived references", () => {
  it("resolves catalog and computed channels without the chart selection", () => {
    expect(validateDerivedExpression("[CAN2:EngineSpeed] - [SpeedAvg]", refs)).toBeNull();
    expect(
      resolveDerivedSources("[CAN2:EngineSpeed] - [SpeedAvg]", refs),
    ).toEqual([
      { name: "CAN2:EngineSpeed", key: "1:512:EngineSpeed" },
      { name: "SpeedAvg", key: "derived:avg" },
    ]);
  });

  it("still refuses an ambiguous bare name", () => {
    expect(validateDerivedExpression("[EngineSpeed] * 2", refs)).toBe(
      "[EngineSpeed] is ambiguous; use [Bus:Message:Signal]",
    );
    expect(validateDerivedExpression("[derived:SpeedAvg]", refs)).toBeNull();
  });

  it("uses the frame qualifier when one bus repeats the name", () => {
    const sameBus: DerivedReference[] = [
      {
        key: "1:199:Sig",
        name: "Sig",
        bus: "CAN2",
        frame: "WheelInfoIEEE",
        frameId: "0x0C7",
      },
      {
        key: "1:200:Sig",
        name: "Sig",
        bus: "CAN2",
        frame: "WheelInfo",
        frameId: "0x0C8",
      },
    ];
    expect(validateDerivedExpression("[CAN2:WheelInfoIEEE:Sig]", sameBus)).toBeNull();
    expect(validateDerivedExpression("[CAN2:0x0C7:Sig]", sameBus)).toBeNull();
    expect(validateDerivedExpression("[CAN2:Sig]", sameBus)).toBe(
      "[CAN2:Sig] is ambiguous; use [Bus:Message:Signal]",
    );
    expect(
      resolveDerivedSources("[CAN2:WheelInfo:Sig]", sameBus),
    ).toEqual([{ name: "CAN2:WheelInfo:Sig", key: "1:200:Sig" }]);
  });
});

describe("stateless math functions", () => {
  const series: SignalSeries[] = [
    {
      key: "0:256:A",
      name: "A",
      bus: "CAN1",
      unit: "",
      color: 0,
      read: false,
      points: [
        [0, 0],
        [1, 10],
        [2, 20],
      ],
    },
  ];

  it("validates names and arity", () => {
    expect(validateDerivedExpression("round([A])", series)).toBeNull();
    expect(validateDerivedExpression("clamp([A], 0, 10)", series)).toBeNull();
    expect(validateDerivedExpression("pow([A], 2)", series)).toBeNull();
    expect(validateDerivedExpression("clamp([A], 0)", series)).toBe(
      "clamp() takes three arguments",
    );
    expect(validateDerivedExpression("pow([A])", series)).toBe(
      "pow() takes two arguments",
    );
    expect(validateDerivedExpression("nope([A])", series)).toBe(
      "unknown function nope()",
    );
  });

  it("evaluates the shared clamp/round/mod semantics", () => {
    expect(conditionEvents("clamp([A], 0, 10) > 5", series)).toEqual({
      times: [1],
      error: null,
    });
    expect(conditionEvents("round([A] / 10) == 1", series)).toEqual({
      times: [1],
      error: null,
    });
    expect(conditionEvents("mod([A], 6) == 4", series)).toEqual({
      times: [1],
      error: null,
    });
  });
});

describe("window math functions", () => {
  const series: SignalSeries[] = [
    {
      key: "0:256:A",
      name: "A",
      bus: "CAN1",
      unit: "",
      color: 0,
      read: false,
      points: [
        [0, 0],
        [0.25, 10],
        [0.5, 20],
        [0.75, 30],
        [1, 40],
      ],
    },
  ];

  it("requires a direct signal and a positive window", () => {
    expect(validateDerivedExpression("moving_avg([A], 1)", series)).toBeNull();
    expect(validateDerivedExpression("integral([A], 0.5)", series)).toBeNull();
    expect(validateDerivedExpression("moving_avg([A] + 1, 1)", series)).toBe(
      "moving_avg() needs a direct [signal] reference",
    );
    expect(validateDerivedExpression("moving_avg([A], 0)", series)).toBe(
      "moving_avg() window must be a positive number of seconds",
    );
    expect(validateDerivedExpression("moving_avg([A])", series)).toBe(
      "moving_avg() takes a [signal] and a window in seconds",
    );
  });

  it("evaluates windows against the trailing samples", () => {
    expect(conditionEvents("moving_avg([A], 1) > 15", series)).toEqual({
      times: [1],
      error: null,
    });
    expect(conditionEvents("moving_max([A], 0.5) >= 30", series)).toEqual({
      times: [0.75],
      error: null,
    });
    expect(conditionEvents("integral([A], 1) > 10", series)).toEqual({
      times: [0.75],
      error: null,
    });
    expect(conditionEvents("slope([A], 1) > 30", series)).toEqual({
      times: [0.25],
      error: null,
    });
  });
});

describe("stateful math functions", () => {
  const series: SignalSeries[] = [
    {
      key: "0:256:A",
      name: "A",
      bus: "CAN1",
      unit: "",
      color: 0,
      read: false,
      points: [
        [0, 0],
        [0.5, 10],
        [1, 20],
      ],
    },
  ];

  it("validates stateful calls and their single-use rule", () => {
    expect(validateDerivedExpression("integral([A])", series)).toBeNull();
    expect(validateDerivedExpression("lowpass([A], 0.5)", series)).toBeNull();
    expect(validateDerivedExpression("integral([A]) + lowpass([A], 0.5)", series)).toBe(
      "use at most one integral()/lowpass() per derived signal; chain derived signals instead",
    );
    expect(validateDerivedExpression("lowpass([A])", series)).toBe(
      "lowpass() takes a [signal] and a time constant in seconds",
    );
    expect(validateDerivedExpression("lowpass([A], 0)", series)).toBe(
      "lowpass() time constant must be a positive number of seconds",
    );
  });

  it("accumulates integral and filters lowpass in time order", () => {
    expect(conditionEvents("integral([A]) > 5", series)).toEqual({
      times: [1],
      error: null,
    });
    expect(conditionEvents("lowpass([A], 0.5) > 10", series)).toEqual({
      times: [1],
      error: null,
    });
  });
});
