import { describe, it, expect } from "vitest"
import { formatBytes } from "@/lib/utils"
import { splitSize } from "@/lib/phpSize"
import { getSiteUrl } from "@/lib/siteUrl"

describe("formatBytes", () => {
  it.each([
    [0, "0 B"],
    [1023, "1023 B"],
    [1024, "1.0 KB"],
    [1536, "1.5 KB"],
    [1048576, "1.0 MB"],
    [1073741824, "1.0 GB"],
  ])("%i -> %s", (bytes, expected) => {
    expect(formatBytes(bytes)).toBe(expected)
  })
})

describe("splitSize", () => {
  it.each([
    ["128M", { value: "128", unit: "M" }],
    ["512m", { value: "512", unit: "M" }],
    ["-1", { value: "-1", unit: "" }],
    ["", { value: "", unit: "M" }],
  ])("%j", (raw, expected) => {
    expect(splitSize(raw)).toEqual(expected)
  })
})

describe("getSiteUrl", () => {
  it.each([
    ["a.test", false, 80, 443, "http://a.test"],
    ["a.test", false, 8080, 8443, "http://a.test:8080"],
    ["a.test", true, 80, 443, "https://a.test"],
    ["a.test", true, 8080, 8443, "https://a.test:8443"],
  ])("%s ssl=%s %i/%i", (domain, ssl, port, sslPort, expected) => {
    expect(getSiteUrl(domain, ssl, port, sslPort)).toBe(expected)
  })
})
