import { describe, expect, it } from "vitest";

import { formatTime, parseTime, scheduleErrorKey, weekdayName } from "./schedule-panel";

describe("schedule helpers", () => {
  it("reads and writes times", () => {
    expect(parseTime("09:30")).toEqual({ hour: 9, minute: 30 });
    expect(parseTime("24:00")).toBeNull();
    expect(parseTime("nine")).toBeNull();
    expect(formatTime(7, 5)).toBe("07:05");
  });
  it("names ISO weekdays", () => {
    expect(weekdayName(1, "en")).toBe("Monday");
    expect(weekdayName(7, "en")).toBe("Sunday");
  });
  it("knows the schedule errors", () => {
    expect(scheduleErrorKey("not_allowed")).toBe("scheduleError.not_allowed");
    expect(scheduleErrorKey("unavailable")).toBe("scheduleError.other");
  });
});
