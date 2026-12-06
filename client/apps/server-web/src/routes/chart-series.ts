/** Keep missing samples as gaps instead of implying a measured zero. */
export function chartSegments<T>(points: T[], value: (point: T) => number | null | undefined, x: (point: T) => number, y: (value: number) => number): string[] {
  const segments: string[] = [];
  let current: string[] = [];
  for (const point of points) {
    const sample = value(point);
    if (sample != null && Number.isFinite(sample)) current.push(`${x(point)},${y(sample)}`);
    else if (current.length) { segments.push(current.join(" ")); current = []; }
  }
  if (current.length) segments.push(current.join(" "));
  return segments;
}
