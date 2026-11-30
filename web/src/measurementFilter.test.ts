import { describe, expect, it } from "vitest";
import { measurementFilterMatches, parseMeasurementFilter } from "./measurementFilter";

const can = (ch: number, id: number, ext = false) => ({
  kind: "can",
  ch,
  id,
  ext,
});

describe("measurementFilter", () => {
  it("parses CAN channel, bare id and FlexRay slot tokens", () => {
    expect(parseMeasurementFilter("CAN1:100, 3F4x, FR0:13")).toEqual([
      { kind: "can", channel: 0, id: 0x100, ext: false },
      { kind: "can", channel: null, id: 0x3f4, ext: true },
      { kind: "fr", bus: 0, slot: 13 },
    ]);
  });

  it("empty text admits everything", () => {
    expect(measurementFilterMatches("", can(0, 0x100))).toBe(true);
  });

  it("CAN channel filters do not leak across buses", () => {
    expect(measurementFilterMatches("CAN1:100", can(0, 0x100))).toBe(true);
    expect(measurementFilterMatches("CAN1:100", can(1, 0x100))).toBe(false);
    expect(measurementFilterMatches("100", can(1, 0x100))).toBe(true);
  });

  it("FlexRay slots match by bus and slot, not by CAN id", () => {
    expect(
      measurementFilterMatches("FR0:13", {
        kind: "fr",
        ch: 0,
        id: 13,
        ext: false,
      }),
    ).toBe(true);
    expect(measurementFilterMatches("FR0:13", can(0, 13))).toBe(false);
  });
});
