import { describe, expect, it } from "vitest";
import { rowsAtOrBefore } from "./TraceTable";
import type { Frame } from "../types";

function frame(tUs: number): Frame {
  return {
    kind: "can",
    addr: "0x100",
    tUs,
    bus: 0,
    busName: "CAN1",
    id: 256,
    extended: false,
    name: "EngineStatus",
    dir: "Rx",
    len: 8,
    data: "00",
    fd: false,
    brs: false,
  };
}

describe("trace unread count", () => {
  it("counts rows newer than the last frame the reader saw", () => {
    const rows = [50, 40, 30, 20, 10].map(frame);
    expect(rowsAtOrBefore(rows, 100)).toBe(0);
    expect(rowsAtOrBefore(rows, 40)).toBe(1);
    expect(rowsAtOrBefore(rows, 35)).toBe(2);
    expect(rowsAtOrBefore(rows, 10)).toBe(4);
    expect(rowsAtOrBefore(rows, 0)).toBe(5);
  });
});
