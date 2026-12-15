import { beforeEach, describe, expect, it, vi } from "vitest"
import type { LogLine } from "@/types/ssl"

let handler: ((e: { payload: LogLine }) => void) | null = null
const unlistenFn = vi.fn()

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (_name: string, cb: (e: { payload: LogLine }) => void) => {
    handler = cb
    return unlistenFn
  }),
}))
vi.mock("@/lib/tauri", () => ({
  logStartTailing: vi.fn(async () => {}),
  logStopTailing: vi.fn(async () => {}),
  logReadFile: vi.fn(async () => []),
}))

import { useLogStore } from "@/stores/logStore"

const emit = (file: string, line: string) => handler!({ payload: { file, line } })

beforeEach(() => {
  useLogStore.setState({ lines: [], selectedFile: null, tailing: false, tailedFile: null, _unlisten: null })
  handler = null
  vi.clearAllMocks()
})

describe("logStore tailing", () => {
  it("ignores lines that belong to another file", async () => {
    await useLogStore.getState().startTailing("/logs/a.log")
    emit("b.log", "from b")
    emit("a.log", "from a")
    expect(useLogStore.getState().lines).toEqual(["from a"])
  })

  it("keeps only the last 1000 lines", async () => {
    await useLogStore.getState().startTailing("/logs/a.log")
    for (let i = 0; i < 1200; i++) emit("a.log", `l${i}`)
    const { lines } = useLogStore.getState()
    expect(lines).toHaveLength(1000)
    expect(lines[0]).toBe("l200")
    expect(lines[999]).toBe("l1199")
  })

  it("registers one listener when Tail is clicked twice quickly", async () => {
    const { startTailing } = useLogStore.getState()
    await Promise.all([startTailing("/logs/a.log"), startTailing("/logs/a.log")])
    const { listen } = await import("@tauri-apps/api/event")
    const stillActive = vi.mocked(listen).mock.calls.length - unlistenFn.mock.calls.length
    expect(stillActive).toBe(1)
  })

  it("selecting another file stops the running tail", async () => {
    await useLogStore.getState().startTailing("/logs/a.log")
    await useLogStore.getState().readFile("/logs/b.log")
    expect(useLogStore.getState().tailing).toBe(false)
    expect(unlistenFn).toHaveBeenCalledTimes(1)
    expect(useLogStore.getState().selectedFile).toBe("/logs/b.log")
  })
})
