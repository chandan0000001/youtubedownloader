const INDIA_OFFSET_MINUTES = 5 * 60 + 30;
const DAY_START_MINUTES = 7 * 60;
const NIGHT_START_MINUTES = 16 * 60;

function indiaClock(date: Date) {
  return new Date(date.getTime() + INDIA_OFFSET_MINUTES * 60_000);
}

export function isIndiaDaytime(date = new Date()): boolean {
  const india = indiaClock(date);
  const minuteOfDay = india.getUTCHours() * 60 + india.getUTCMinutes();
  return minuteOfDay >= DAY_START_MINUTES && minuteOfDay < NIGHT_START_MINUTES;
}

export function millisecondsUntilIndiaThemeChange(date = new Date()): number {
  const india = indiaClock(date);
  const minuteOfDay = india.getUTCHours() * 60 + india.getUTCMinutes();
  const nextHour =
    minuteOfDay < DAY_START_MINUTES || minuteOfDay >= NIGHT_START_MINUTES
      ? 7
      : 16;
  const nextDay = minuteOfDay >= NIGHT_START_MINUTES ? 1 : 0;
  const localBoundary = Date.UTC(
    india.getUTCFullYear(),
    india.getUTCMonth(),
    india.getUTCDate() + nextDay,
    nextHour,
  );
  return localBoundary - INDIA_OFFSET_MINUTES * 60_000 - date.getTime();
}
