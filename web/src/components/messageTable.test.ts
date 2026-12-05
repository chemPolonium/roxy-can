import { describe, expect, it } from "vitest";
import { messageBlockHeight, messageIndexAt } from "./MessageTable";
import type { Message, MessageSignal } from "../types";

function message(signals?: MessageSignal[]): Message {
  return {
    key: "can:0:256:false",
    kind: "can",
    addr: "0x100",
    bus: 0,
    busName: "CAN1",
    id: 256,
    extended: false,
    name: "EngineStatus",
    count: 1,
    cycleMs: 10,
    len: 8,
    data: "00",
    signalCount: signals === undefined ? 3 : signals.length,
    signals,
  };
}

function signals(count: number): MessageSignal[] {
  return Array.from({ length: count }, (_, index) => ({
    name: `S${index}`,
    value: `${index}`,
    raw: index,
    unit: "",
  }));
}

describe("message table virtualization", () => {
  it("keeps a collapsed row and an unloaded expansion one row tall", () => {
    expect(messageBlockHeight(message(), "", false)).toBe(21);
    expect(messageBlockHeight(message([]), "", false)).toBe(21);
  });

  it("adds the filter row and the visible signal rows", () => {
    expect(messageBlockHeight(message(signals(20)), "", false)).toBe(
      21 + 24 + 20 * 19,
    );
    expect(messageBlockHeight(message(signals(20)), "no-match", false)).toBe(
      21 + 24 + 19,
    );
  });

  it("maps a scroll position to the first block whose bottom is past it", () => {
    const offsets = [0, 21, 42, 63];
    expect(messageIndexAt(offsets, 0)).toBe(0);
    expect(messageIndexAt(offsets, 20)).toBe(0);
    expect(messageIndexAt(offsets, 21)).toBe(1);
    expect(messageIndexAt(offsets, 62)).toBe(2);
    expect(messageIndexAt(offsets, 999)).toBe(3);
  });
});
