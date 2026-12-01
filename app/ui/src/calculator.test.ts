import { expect, it } from "vitest";
import { calculate } from "./calculator";

// Monday, 30 November 2026, 14:30 local time.
const NOW = new Date(2026, 10, 30, 14, 30);
const result = (text: string) => calculate(text, NOW)?.result;
const note = (text: string) => calculate(text, NOW)?.note;

it("calculates arithmetic and nothing that is not arithmetic", () => {
  expect(result("(12 + 8) / 4")).toBe("5");
  expect(result("2^3^2")).toBe("512");
  expect(result("-2^2")).toBe("-4");
  expect(result("10 % 3")).toBe("1");
  expect(result("= 1e3 ÷ 2")).toBe("500");
  expect(result("6 × (2 − 1)")).toBe("6");
  expect(result("1 / 0")).toBeUndefined();
  expect(result("1 2 + 3")).toBeUndefined();
  expect(result("alert(1+2)")).toBeUndefined();
  expect(result("constructor(1)")).toBeUndefined();
  expect(result("9".repeat(161))).toBeUndefined();
});

it("reads a comma as the decimal separator", () => {
  expect(result("320,74 + 20%")).toBe("384.888");
  expect(result("1,5 * 2")).toBe("3");
  expect(result("round(3,456; 2)")).toBe("3.46");
  expect(result("round(3.456, 2)")).toBe("3.46");
});

it("adds, takes off and compares percentages", () => {
  expect(result("320.74+20%")).toBe("384.888");
  expect(result("200 - 15%")).toBe("170");
  expect(result("200 * 15%")).toBe("30");
  expect(result("100 + 10% + 5%")).toBe("115.5");
  expect(result("10% + 5%")).toBe("15%");
  expect(result("15% of 60")).toBe("9");
  expect(result("15 percent of 60")).toBe("9");
  expect(result("15% of 60 + 5")).toBe("14");
  expect(result("20% off 80")).toBe("64");
  expect(result("50 is what % of 200")).toBe("25%");
  expect(result("50 / 200 in %")).toBe("25%");
});

it("moves dates by days, weeks, months and years", () => {
  expect(result("30.11.2026 + 5 days")).toBe("5.12.2026");
  expect(note("30.11.2026 + 5 days")).toBe("Saturday");
  expect(result("5 days + 30.11.2026")).toBe("5.12.2026");
  expect(result("2026-11-30 + 5 days")).toBe("5.12.2026");
  expect(result("30.11.26 - 1 week")).toBe("23.11.2026");
  expect(result("today + 3 weeks")).toBe("21.12.2026");
  expect(result("tomorrow - 2 days")).toBe("29.11.2026");
  expect(result("31.1.2027 + 1 month")).toBe("28.2.2027");
  expect(result("29.2.2028 + 1 year")).toBe("28.2.2029");
  expect(result("today + 1 year 2 months")).toBe("30.1.2028");
  expect(result("= today")).toBe("30.11.2026");
  expect(result("31.2.2026 + 1 day")).toBeUndefined();
  expect(result("30.11.2026 + 36 h")).toBeUndefined();
  expect(result("30.11.2026 + 5")).toBeUndefined();
});

it("measures the time between dates", () => {
  expect(result("24.12.2026 - today")).toBe("24 days");
  expect(result("24.12. - today")).toBe("24 days");
  expect(result("1.12.2026 - 30.11.2026")).toBe("1 day");
  expect(result("days until 24.12.2026")).toBe("24 days");
  expect(result("weeks until 28.12.2026")).toBe("4 weeks");
  expect(result("days since 1.11.2026")).toBe("29 days");
  expect(result("weekday of 24.12.2026")).toBe("Thursday");
  expect(result("weekday of today + 1 day")).toBe("Tuesday");
  expect(result("week of 24.12.2026")).toBe("52");
  expect(result("week of 1.1.2027")).toBe("53");
});

it("adds to times of day and to lengths of time", () => {
  expect(result("14:30 + 45 min")).toBe("15:15");
  expect(result("23:30 + 45 min")).toBe("00:15");
  expect(note("23:30 + 45 min")).toBe("+1 day");
  expect(result("now + 1 h")).toBe("15:30");
  expect(result("17:00 - 08:15")).toBe("8 h 45 min");
  expect(result("1h 30min + 50min")).toBe("2 h 20 min");
  expect(result("90 min + 30 min")).toBe("120 min");
  expect(result("90 min in h")).toBe("1.5 h");
  expect(result("2 weeks + 3 days")).toBe("17 days");
  expect(result("5 days * 2")).toBe("10 days");
  expect(result("1 day in h")).toBe("24 h");
});

it("converts between units of one kind", () => {
  expect(result("5 km in mi")).toBe("3.1069 mi");
  expect(result("70 kg in lb")).toBe("154.3236 lb");
  expect(result("20 °C in °F")).toBe("68 °F");
  expect(result("20 c to f")).toBe("68 °F");
  expect(result("3 GB in MB")).toBe("3000 MB");
  expect(result("10 in in cm")).toBe("25.4 cm");
  expect(result("5 ft 3 in in cm")).toBe("160.02 cm");
  expect(result("5 km + 300 m")).toBe("5.3 km");
  expect(result("5 km + 10%")).toBe("5.5 km");
  expect(result("100 km/h in mph")).toBe("62.1371 mph");
  expect(result("1500 kWh in MWh")).toBe("1.5 MWh");
  expect(result("10 km / 4")).toBe("2.5 km");
  expect(result("10 km / 2 km")).toBe("5");
  expect(result("1 acre in m2")).toBe("4046.8564 m²");
  expect(result("5 km in kg")).toBeUndefined();
  expect(result("5 km + 3")).toBeUndefined();
});

it("knows a few functions and constants", () => {
  expect(result("sqrt(2)")).toBe("1.4142135623731");
  expect(result("max(3; 7; 5) - min(3, 7)")).toBe("4");
  expect(result("abs(-3) + floor(2.7) + ceil(2.1)")).toBe("8");
  expect(result("2 * pi")).toBe("6.2831853071796");
  expect(result("ln(e)")).toBe("1");
});

it("stays out of the way of a search", () => {
  for (const text of ["safari", "e", "pi", "today", "now", "42", "5 km", "1h 30min", "20%", "30.11.2026", "14:30",
    "1password", "7-zip", "7 days to die", "2 in 1", "pi-hole", "c++", "min", "week", "m4a to mp3"]) {
    expect(result(text), text).toBeUndefined();
  }
});
