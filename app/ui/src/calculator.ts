// The launcher's calculator: arithmetic, percentages, units, dates and times of day.
// Everything is worked out here from the typed text. Nothing is evaluated as code.

/** What the launcher shows: the result, and a line of context such as a date's weekday. */
export interface Calculation { result: string; note: string }

interface Unit {
  dimension: string;
  /** The label after 1, and after any other number. */
  one: string;
  many: string;
  /** A value in the dimension's base unit is `(value + offset) * scale`. */
  scale: number;
  offset: number;
  /** For "month" and "year": how many calendar months, which is what a date moves by. */
  months: number;
}

type Value =
  | { kind: "number"; value: number }
  | { kind: "percent"; value: number }
  /** A measure of anything but time, in its own unit. */
  | { kind: "amount"; value: number; unit: Unit }
  /** A length of time. Without a unit it is shown in parts: "2 h 20 min". */
  | { kind: "span"; months: number; seconds: number; unit?: Unit }
  /** Days since 1.1.1970. */
  | { kind: "date"; day: number }
  /** Minutes since midnight. May lie outside the day after a calculation. */
  | { kind: "time"; minutes: number }
  | { kind: "text"; value: string };

/** A word or a sign as typed, or what a number, a date or a time of day stands for. */
type Token = string | Value;

const DAY = 86400;
/** A twelfth of 365.25 days: what a month is when it is converted, not added to a date. */
const MONTH = 2629800;
const UNITS = new Map<string, Unit>();

/** Each row: the names of a unit, the first of them its label ("one|many" where they
 *  differ), and its size in the dimension's base unit. Names are matched in lower case. */
function define(dimension: string, rows: [names: string, scale: number, offset?: number][]) {
  for (const [names, scale, offset = 0] of rows) {
    const [label = "", ...others] = names.split(" ");
    const [one = "", many = one] = label.split("|");
    const unit = { dimension, one, many, scale, offset, months: 0 };
    for (const name of [one, many, ...others]) UNITS.set(name.toLowerCase(), unit);
  }
}

define("time", [
  ["ms", 0.001], ["s sec secs second seconds", 1], ["min mins minute minutes", 60], ["h hr hrs hour hours", 3600],
  ["day|days d", DAY], ["week|weeks wk wks", 7 * DAY], ["month|months mo", MONTH], ["year|years y yr yrs", 12 * MONTH],
]);
UNITS.get("month")!.months = 1;
UNITS.get("year")!.months = 12;
define("length", [
  ["mm millimeter millimeters millimetre millimetres", 0.001], ["cm centimeter centimeters centimetre centimetres", 0.01],
  ["m meter meters metre metres", 1], ["km kilometer kilometers kilometre kilometres", 1000],
  ["in inch inches", 0.0254], ["ft foot feet", 0.3048], ["yd yard yards", 0.9144], ["mi mile miles", 1609.344],
  ["nmi", 1852],
]);
define("mass", [
  ["mg", 1e-6], ["g gram grams", 0.001], ["kg kilo kilos kilogram kilograms", 1], ["t tonne tonnes ton tons", 1000],
  ["oz ounce ounces", 0.028349523125], ["lb lbs pound pounds", 0.45359237], ["st stone", 6.35029318],
]);
define("temperature", [
  ["°C c celsius", 1, 273.15], ["°F f fahrenheit", 5 / 9, 459.67], ["K kelvin", 1],
]);
define("data", [
  ["bit bits", 0.125], ["B byte bytes", 1], ["kB", 1e3], ["MB", 1e6], ["GB", 1e9], ["TB", 1e12], ["PB", 1e15],
  ["KiB", 1024], ["MiB", 1024 ** 2], ["GiB", 1024 ** 3], ["TiB", 1024 ** 4],
  ["kbit", 125], ["Mbit", 125e3], ["Gbit", 125e6],
]);
define("volume", [
  ["ml", 0.001], ["cl", 0.01], ["dl", 0.1], ["l liter liters litre litres", 1], ["m³ m3", 1000],
  ["gal gallon gallons", 3.785411784], ["qt quart quarts", 0.946352946], ["pt pint pints", 0.473176473],
  ["cup|cups", 0.2365882365], ["floz", 0.0295735295625], ["tbsp", 0.01478676478125], ["tsp", 0.00492892159375],
]);
define("area", [
  ["mm² mm2", 1e-6], ["cm² cm2", 1e-4], ["m² m2 sqm", 1], ["km² km2", 1e6], ["ha hectare hectares", 1e4],
  ["acre|acres", 4046.8564224], ["ft² ft2 sqft", 0.09290304],
]);
define("speed", [
  ["km/h kmh kph", 1 / 3.6], ["m/s", 1], ["mph", 0.44704], ["kn knot knots", 1852 / 3600],
]);
define("energy", [
  ["J joule joules", 1], ["kJ", 1e3], ["MJ", 1e6], ["Wh", 3600], ["kWh", 3.6e6], ["MWh", 3.6e9], ["GWh", 3.6e12],
  ["cal", 4.184], ["kcal", 4184],
]);
define("power", [
  ["W watt watts", 1], ["kW", 1e3], ["MW", 1e6], ["GW", 1e9], ["hp", 745.699872], ["PS", 735.49875],
]);

const FUNCTIONS = new Map<string, (...values: number[]) => number>([
  ["sqrt", Math.sqrt], ["cbrt", Math.cbrt], ["abs", Math.abs], ["floor", Math.floor], ["ceil", Math.ceil],
  // Shifting the decimal point in text keeps 1.005 from rounding down to 1.
  ["round", (value, places = 0) => Number(`${Math.round(Number(`${value}e${places}`))}e${-places}`)],
  ["min", Math.min], ["max", Math.max], ["ln", Math.log], ["log", Math.log10], ["exp", Math.exp],
  ["sin", Math.sin], ["cos", Math.cos], ["tan", Math.tan],
]);
const CONSTANTS = new Map([["pi", Math.PI], ["π", Math.PI], ["e", Math.E]]);
const DAYS = new Map([["today", 0], ["tomorrow", 1], ["yesterday", -1]]);
const WEEKDAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
/** From a unit to a date: "days until 24.12.2026". Positive counts toward the date. */
const TOWARD = new Map([["until", 1], ["till", 1], ["to", 1], ["since", -1]]);

// In turn: a date as 30.11.2026 or 30.11., a date as 2026-11-30, a time of day, a number
// with a point or a comma, and a word or a sign.
const TOKEN = new RegExp([
  String.raw`\s*(?:(\d{1,2})\.(\d{1,2})\.(\d{4}|\d{2})?(?![\d.])`,
  String.raw`(\d{4})-(\d{2})-(\d{2})(?![\d-])`,
  String.raw`(\d{1,2}):(\d{2})(?![\d:])`,
  String.raw`((?:\d+(?:\.\d*|,\d+)?|[.,]\d+)(?:e[+-]?\d+)?)`,
  String.raw`(km\/h|m\/s|[a-zµπ°]+(?:[²³]|[23](?![\d.,]))?|[()+\-*/%^;,]))`,
].join("|"), "y");

/** Thrown for anything that is not a calculation. Not an Error: no stack is needed. */
const NOT_ONE = Symbol("not a calculation");
function fail(): never {
  throw NOT_ONE;
}

const whole = (value: number) => Math.abs(value - Math.round(value)) < 1e-9;
const seconds = (span: { months: number; seconds: number }) => span.months * MONTH + span.seconds;
const stamp = (day: number) => new Date(day * DAY * 1000);

function dayOf(year: number, month: number, day: number): number | undefined {
  const time = Date.UTC(year, month - 1, day);
  const date = new Date(time);
  // 31.2. would otherwise turn into a day in March.
  if (date.getUTCMonth() === month - 1 && date.getUTCDate() === day) return time / 1000 / DAY;
}

function tokens(text: string, today: number, year: number): Token[] | undefined {
  const list: Token[] = [];
  TOKEN.lastIndex = 0;
  while (TOKEN.lastIndex < text.length) {
    const at = TOKEN.lastIndex;
    const found = TOKEN.exec(text);
    if (!found) return /\S/.test(text.slice(at)) ? undefined : list;
    const [, day, month, short, isoYear, isoMonth, isoDay, hour, minute, number, word] = found;
    if (day || isoYear) {
      const date = day
        ? dayOf(short ? Number(short) + (short.length === 2 ? 2000 : 0) : year, Number(month), Number(day))
        : dayOf(Number(isoYear), Number(isoMonth), Number(isoDay));
      if (date === undefined) return;
      list.push({ kind: "date", day: date });
    } else if (hour) {
      if (Number(hour) > 23 || Number(minute) > 59) return;
      list.push({ kind: "time", minutes: Number(hour) * 60 + Number(minute) });
    } else if (number) list.push({ kind: "number", value: Number(number.replace(",", ".")) });
    else if (word) list.push(DAYS.has(word) ? { kind: "date", day: today + DAYS.get(word)! } : word === "percent" ? "%" : word);
  }
  return list;
}

/** A number, or a percentage as the fraction it is. */
function number(value: Value): number {
  if (value.kind === "number") return value.value;
  if (value.kind === "percent") return value.value / 100;
  return fail();
}

function measure(value: number, unit: Unit): Value {
  if (unit.dimension !== "time") return { kind: "amount", value, unit };
  return unit.months ? { kind: "span", months: value * unit.months, seconds: 0, unit }
    : { kind: "span", months: 0, seconds: value * unit.scale, unit };
}

function convert(value: Value, unit: Unit): Value {
  if (value.kind === "span" && unit.dimension === "time") {
    return unit.months ? { kind: "span", months: seconds(value) / MONTH, seconds: 0, unit }
      : { kind: "span", months: 0, seconds: seconds(value), unit };
  }
  if (value.kind === "amount" && value.unit.dimension === unit.dimension) {
    return { kind: "amount", value: (value.value + value.unit.offset) * value.unit.scale / unit.scale - unit.offset, unit };
  }
  return fail();
}

function scale(value: Value, by: number): Value {
  switch (value.kind) {
    case "number": case "amount": return { ...value, value: value.value * by };
    case "percent": return { kind: "number", value: value.value / 100 * by };
    case "span": return { ...value, months: value.months * by, seconds: value.seconds * by };
    default: return fail();
  }
}

/** `date`, `months` calendar months on. A day the month does not have becomes its last. */
function monthsOn(date: number, months: number) {
  const from = stamp(date);
  const year = from.getUTCFullYear();
  const month = from.getUTCMonth() + months;
  const last = new Date(Date.UTC(year, month + 1, 0)).getUTCDate();
  return Date.UTC(year, month, Math.min(from.getUTCDate(), last)) / 1000 / DAY;
}

/** A date moves by whole months and whole days only. */
function moved(date: number, span: { months: number; seconds: number }, sign: number): Value {
  const months = sign * span.months;
  const days = sign * span.seconds / DAY;
  if (!whole(months) || !whole(days)) fail();
  return { kind: "date", day: monthsOn(date, Math.round(months)) + Math.round(days) };
}

function add(left: Value, right: Value, sign: 1 | -1): Value {
  if (right.kind === "percent") {
    if (left.kind === "percent") return { kind: "percent", value: left.value + sign * right.value };
    // 320 + 20% is 320 and a fifth of it.
    return scale(left, 1 + sign * right.value / 100);
  }
  if (left.kind === "percent") left = { kind: "number", value: left.value / 100 };
  if (left.kind === "number" && right.kind === "number") return { kind: "number", value: left.value + sign * right.value };
  if (left.kind === "amount" && right.kind === "amount" && left.unit.dimension === right.unit.dimension) {
    // The right side is a difference, so 20 °C + 9 °F is 25 °C.
    return { ...left, value: left.value + sign * right.value * right.unit.scale / left.unit.scale };
  }
  if (left.kind === "span" && right.kind === "span") {
    return {
      kind: "span", months: left.months + sign * right.months, seconds: left.seconds + sign * right.seconds,
      unit: left.unit === right.unit ? left.unit : undefined,
    };
  }
  if (left.kind === "date" && right.kind === "span") return moved(left.day, right, sign);
  if (left.kind === "span" && right.kind === "date" && sign === 1) return moved(right.day, left, 1);
  if (left.kind === "date" && right.kind === "date" && sign === -1) {
    return { kind: "span", months: 0, seconds: (left.day - right.day) * DAY, unit: UNITS.get("day") };
  }
  if (left.kind === "time" && right.kind === "span") return { kind: "time", minutes: left.minutes + sign * seconds(right) / 60 };
  if (left.kind === "span" && right.kind === "time" && sign === 1) return { kind: "time", minutes: right.minutes + seconds(left) / 60 };
  if (left.kind === "time" && right.kind === "time" && sign === -1) {
    return { kind: "span", months: 0, seconds: (left.minutes - right.minutes) * 60 };
  }
  return fail();
}

function divide(left: Value, right: Value): Value {
  if (left.kind === "span" && right.kind === "span") return { kind: "number", value: seconds(left) / seconds(right) };
  if (left.kind === "amount" && right.kind === "amount") {
    const same = convert(left, right.unit);
    return { kind: "number", value: (same as typeof left).value / right.value };
  }
  return scale(left, 1 / number(right));
}

/** ISO 8601: the week that holds the year's first Thursday is week 1. */
function week(day: number) {
  const thursday = day - (stamp(day).getUTCDay() + 6) % 7 + 3;
  const first = Date.UTC(stamp(thursday).getUTCFullYear(), 0, 1) / 1000 / DAY;
  return Math.floor((thursday - first) / 7) + 1;
}

const plain = (value: number) => String(Number(value.toPrecision(14)));
/** A measure: four decimal places are plenty, or six digits for one below 1. */
const rounded = (value: number) => String(Number(Math.abs(value) < 1 ? value.toPrecision(6) : value.toFixed(4)));
const labelled = (value: number, unit: Unit) => `${rounded(value)} ${Math.abs(value) === 1 ? unit.one : unit.many}`;
const two = (value: number) => String(value).padStart(2, "0");

/** A length of time in parts, largest first: "1 year 2 months", "2 h 20 min". */
function parts(span: { months: number; seconds: number }) {
  let { months, seconds: rest } = span;
  // Parts of a month, or months one way and days the other, have no such reading.
  if (!whole(months) || months * rest < 0) [months, rest] = [0, seconds(span)];
  const sign = months < 0 || rest < 0 ? "-" : "";
  months = Math.round(Math.abs(months));
  rest = Math.round(Math.abs(rest) * 1000) / 1000;
  const counts: [number, string, string][] = [
    [Math.floor(months / 12), "year", "years"], [months % 12, "month", "months"],
    [Math.floor(rest / DAY), "day", "days"], [Math.floor(rest % DAY / 3600), "h", "h"],
    [Math.floor(rest % 3600 / 60), "min", "min"], [Number((rest % 60).toFixed(3)), "s", "s"],
  ];
  const shown = counts.filter(([count]) => count).map(([count, one, many]) => `${count} ${count === 1 ? one : many}`);
  return shown.length ? sign + shown.join(" ") : "0 min";
}

function shown(value: Value): Calculation | undefined {
  const of = (result: string, note = "") => ({ result, note });
  switch (value.kind) {
    case "number": return Number.isFinite(value.value) ? of(plain(value.value)) : undefined;
    case "percent": return Number.isFinite(value.value) ? of(`${plain(value.value)}%`) : undefined;
    case "amount": return Number.isFinite(value.value) ? of(labelled(value.value, value.unit)) : undefined;
    case "span": {
      if (!Number.isFinite(seconds(value))) return;
      return of(value.unit ? labelled(seconds(value) / value.unit.scale, value.unit) : parts(value));
    }
    case "date": {
      const date = stamp(value.day);
      if (Number.isNaN(date.getTime())) return;
      return of(`${date.getUTCDate()}.${date.getUTCMonth() + 1}.${date.getUTCFullYear()}`, WEEKDAYS[date.getUTCDay()]);
    }
    case "time": {
      if (!Number.isFinite(value.minutes)) return;
      const total = Math.round(value.minutes * 60);
      const days = Math.floor(total / DAY);
      const rest = total - days * DAY;
      const clock = `${two(Math.floor(rest / 3600))}:${two(Math.floor(rest % 3600 / 60))}${rest % 60 ? `:${two(rest % 60)}` : ""}`;
      return of(clock, days ? `${days > 0 ? "+" : "−"}${Math.abs(days)} ${Math.abs(days) === 1 ? "day" : "days"}` : "");
    }
    case "text": return of(value.value);
  }
}

/**
 * What `input` works out to, or nothing when it is not a calculation: "320.74 + 20%",
 * "30.11.2026 + 5 days", "17:00 - 08:15", "5 km in mi", "sqrt(2)". Text that only names a
 * value ("42", "today", "5 km") is not one unless it starts with "=", so that searching
 * for an app never turns up a result. `now` is the present, for "today" and "now".
 */
export function calculate(input: string, now = new Date()): Calculation | undefined {
  if (input.length > 160) return;
  let text = input.trim().toLowerCase().replaceAll("×", "*").replaceAll("÷", "/").replaceAll("−", "-");
  const explicit = text.startsWith("=");
  if (explicit) text = text.slice(1);
  const today = Date.UTC(now.getFullYear(), now.getMonth(), now.getDate()) / 1000 / DAY;
  const list = tokens(text, today, now.getFullYear());
  if (!list?.length) return;
  let cursor = 0;
  // Whether anything was worked out, not just named.
  let worked = false;

  function take(sign: string) {
    if (list![cursor] !== sign) return false;
    cursor += 1;
    return true;
  }

  /** The unit at `at`. "in" is the inch, except in "in %". */
  function unitAt(at: number) {
    const word = list![at];
    if (typeof word === "string" && !(word === "in" && list![at + 1] === "%")) return UNITS.get(word);
  }

  function date(value: Value) {
    return value.kind === "date" ? value.day : fail();
  }

  function atom(): Value {
    const token = list![cursor++];
    if (token === undefined) return fail();
    if (typeof token !== "string") return token;
    if (token === "(") {
      const value = statement();
      return take(")") ? value : fail();
    }
    const routine = FUNCTIONS.get(token);
    if (routine && take("(")) {
      const values = [number(statement())];
      while (take(";") || take(",")) values.push(number(statement()));
      if (!take(")")) fail();
      worked = true;
      return { kind: "number", value: routine(...values) };
    }
    const constant = CONSTANTS.get(token);
    if (constant !== undefined) return { kind: "number", value: constant };
    if (token === "now") return { kind: "time", minutes: now.getHours() * 60 + now.getMinutes() };
    // "days until 24.12.2026", "weeks since 1.1.2026".
    const unit = UNITS.get(token);
    const toward = TOWARD.get(list![cursor] as string);
    if (unit?.dimension === "time" && toward) {
      cursor += 1;
      worked = true;
      return convert({ kind: "span", months: 0, seconds: toward * (date(expression()) - today) * DAY }, unit);
    }
    if (token === "weekday" || token === "week") {
      take("of");
      const day = date(expression());
      worked = true;
      return token === "week" ? { kind: "number", value: week(day) } : { kind: "text", value: WEEKDAYS[stamp(day).getUTCDay()]! };
    }
    return fail();
  }

  /** Whether `token` can start a value. After "%", that makes the sign a remainder. */
  function starts(token: Token | undefined) {
    return typeof token === "object" || token === "("
      || (typeof token === "string" && (FUNCTIONS.has(token) || CONSTANTS.has(token) || token === "now"));
  }

  function measured(): Value {
    let value = atom();
    for (;;) {
      const token = list![cursor];
      if (token === "%" && value.kind === "number" && !starts(list![cursor + 1])) {
        cursor += 1;
        value = { kind: "percent", value: value.value };
        continue;
      }
      const unit = value.kind === "number" ? unitAt(cursor) : undefined;
      if (unit) {
        cursor += 1;
        value = measure((value as { value: number }).value, unit);
        continue;
      }
      // "1 h 30 min", "5 ft 3 in": more of the same kind follows.
      const next = unitAt(cursor + 1);
      const kind = value.kind === "span" ? "time" : value.kind === "amount" ? value.unit.dimension : undefined;
      if (next && next.dimension === kind && typeof token === "object" && token.kind === "number") {
        cursor += 2;
        value = add(value, measure(token.value, next), 1);
        continue;
      }
      return value;
    }
  }

  function signed(): Value {
    if (take("+")) return signed();
    if (take("-")) {
      const value = signed();
      return value.kind === "percent" ? { kind: "percent", value: -value.value } : scale(value, -1);
    }
    const base = measured();
    if (!take("^")) return base;
    worked = true;
    return { kind: "number", value: number(base) ** number(signed()) };
  }

  function product(): Value {
    let value = signed();
    for (;;) {
      if (take("*")) {
        const right = signed();
        value = right.kind === "amount" || right.kind === "span" ? scale(right, number(value)) : scale(value, number(right));
      } else if (take("/")) value = divide(value, signed());
      else if (take("%")) value = { kind: "number", value: number(value) % number(signed()) };
      // "15% of 60", "20% off 80".
      else if (value.kind === "percent" && take("of")) value = scale(signed(), value.value / 100);
      else if (value.kind === "percent" && take("off")) value = scale(signed(), 1 - value.value / 100);
      else return value;
      worked = true;
    }
  }

  function expression(): Value {
    let value = product();
    for (;;) {
      if (take("+")) value = add(value, product(), 1);
      else if (take("-")) value = add(value, product(), -1);
      else return value;
      worked = true;
    }
  }

  /** An expression, and what it is wanted as: "… in mi", "… in %", "… is what % of …". */
  function statement(): Value {
    let value = expression();
    for (;;) {
      const word = list![cursor];
      if (word === "in" || word === "to" || word === "as") {
        const target = list![cursor + 1];
        const unit = typeof target === "string" ? UNITS.get(target) : undefined;
        if (target !== "%" && !unit) fail();
        cursor += 2;
        value = unit ? convert(value, unit) : { kind: "percent", value: number(value) * 100 };
      } else if (word === "is" && list![cursor + 1] === "what" && list![cursor + 2] === "%" && list![cursor + 3] === "of") {
        cursor += 4;
        value = { kind: "percent", value: number(divide(value, expression())) * 100 };
      } else return value;
      worked = true;
    }
  }

  try {
    const value = statement();
    if (cursor === list.length && (worked || explicit)) return shown(value);
  } catch (error) {
    if (error !== NOT_ONE) throw error;
  }
}
