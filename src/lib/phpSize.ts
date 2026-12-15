// Splits a php.ini size ("128M", "512m", "-1", "") into a number part and a K/M/G unit.
export function splitSize(raw: string): { value: string; unit: string } {
  const trimmed = raw.trim()
  if (trimmed === "") return { value: "", unit: "M" }
  const m = trimmed.match(/^(-?\d+)\s*([KMG]?)$/i)
  if (!m) return { value: trimmed, unit: "" }
  return { value: m[1], unit: m[2].toUpperCase() }
}
