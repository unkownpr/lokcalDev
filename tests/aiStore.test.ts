import { beforeEach, describe, expect, it, vi } from "vitest"
import type { AiStreamChunk, AiToolCall } from "@/types/ai"

let handler: ((e: { payload: AiStreamChunk }) => void) | null = null
const unlistenFn = vi.fn()

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (_name: string, cb: (e: { payload: AiStreamChunk }) => void) => {
    handler = cb
    return unlistenFn
  }),
}))
vi.mock("@/lib/tauri", () => ({
  aiChat: vi.fn(async () => {}),
  aiExecuteTool: vi.fn(async () => "RESULT"),
  aiCancel: vi.fn(async () => {}),
}))

import * as tauri from "@/lib/tauri"
import { useAiStore } from "@/stores/aiStore"

// The backend stamps every chunk with the id of the request it belongs to.
const currentRequest = () => {
  const calls = vi.mocked(tauri.aiChat).mock.calls
  return calls[calls.length - 1][1]
}
const emit = (payload: AiStreamChunk) => handler!({ payload: { ...payload, requestId: currentRequest() } })
const call = (id: string, name: string): AiToolCall => ({
  id,
  type: "function",
  function: { name, arguments: "{}" },
})
const lastAiChatPayload = () => {
  const calls = vi.mocked(tauri.aiChat).mock.calls
  return calls[calls.length - 1][0]
}

beforeEach(() => {
  useAiStore.getState().clearMessages()
  handler = null
  vi.clearAllMocks()
})

describe("aiStore tool approval", () => {
  it("runs a read-only round without approval", async () => {
    await useAiStore.getState().sendMessage("hi")
    emit({ chunkType: "tool_calls", toolCalls: [call("1", "list_sites")] })
    emit({ chunkType: "done" })
    await vi.waitFor(() =>
      expect(useAiStore.getState().messages.some((m) => m.role === "tool" && m.content === "RESULT")).toBe(true),
    )
    expect(vi.mocked(tauri.aiExecuteTool).mock.calls).toEqual([["list_sites", "{}"]])
    expect(useAiStore.getState().pendingApproval).toBeNull()
  })

  it("parks a round with delete_site until approved", async () => {
    await useAiStore.getState().sendMessage("hi")
    emit({ chunkType: "tool_calls", toolCalls: [call("1", "list_sites"), call("2", "delete_site")] })
    emit({ chunkType: "done" })
    await vi.waitFor(() => expect(useAiStore.getState().pendingApproval).not.toBeNull())
    expect(vi.mocked(tauri.aiExecuteTool).mock.calls).toEqual([])

    await useAiStore.getState().approveToolCalls()
    expect(vi.mocked(tauri.aiExecuteTool).mock.calls).toEqual([
      ["list_sites", "{}"],
      ["delete_site", "{}"],
    ])
    expect(useAiStore.getState().pendingApproval).toBeNull()
  })

  it("treats an unknown tool name as state-changing", async () => {
    await useAiStore.getState().executeToolCalls([call("1", "format_disk")])
    expect(useAiStore.getState().pendingApproval?.toolCalls[0].function.name).toBe("format_disk")
    expect(vi.mocked(tauri.aiExecuteTool).mock.calls).toEqual([])
  })

  it("deny answers every call and executes nothing", async () => {
    await useAiStore.getState().sendMessage("hi")
    emit({ chunkType: "tool_calls", toolCalls: [call("1", "stop_service"), call("2", "write_file")] })
    emit({ chunkType: "done" })
    await vi.waitFor(() => expect(useAiStore.getState().pendingApproval).not.toBeNull())

    await useAiStore.getState().denyToolCalls()
    const tools = useAiStore.getState().messages.filter((m) => m.role === "tool")
    expect(tools).toEqual([
      { role: "tool", content: "Error: the user denied this action", toolCallId: "1" },
      { role: "tool", content: "Error: the user denied this action", toolCallId: "2" },
    ])
    expect(vi.mocked(tauri.aiExecuteTool).mock.calls).toEqual([])
    // the chat continues so the model can answer
    expect(lastAiChatPayload().filter((m) => m.role === "tool")).toHaveLength(2)
  })

  it("clearing the chat drops a pending approval", async () => {
    await useAiStore.getState().executeToolCalls([call("1", "create_site")])
    useAiStore.getState().clearMessages()
    expect(useAiStore.getState().pendingApproval).toBeNull()
  })

  it("round limit answers each call with an error", async () => {
    await useAiStore.getState().executeToolCalls([call("1", "list_sites"), call("2", "delete_site")], 8)
    expect(useAiStore.getState().messages).toEqual([
      { role: "tool", content: "Error: tool round limit reached", toolCallId: "1" },
      { role: "tool", content: "Error: tool round limit reached", toolCallId: "2" },
    ])
    expect(vi.mocked(tauri.aiExecuteTool).mock.calls).toEqual([])
  })
})

describe("aiStore streaming", () => {
  it("joins content chunks into one assistant message", async () => {
    await useAiStore.getState().sendMessage("hi")
    emit({ chunkType: "content", content: "He" })
    emit({ chunkType: "content", content: "llo" })
    emit({ chunkType: "done" })
    expect(useAiStore.getState().messages).toEqual([
      { role: "user", content: "hi" },
      { role: "assistant", content: "Hello" },
    ])
    expect(useAiStore.getState().streaming).toBe(false)
  })

  it("does not resend an empty assistant message after a stream error", async () => {
    await useAiStore.getState().sendMessage("first")
    emit({ chunkType: "error", error: "boom" })
    expect(useAiStore.getState().messages).toEqual([{ role: "user", content: "first" }])

    await useAiStore.getState().sendMessage("second")
    expect(lastAiChatPayload()).toEqual([
      { role: "user", content: "first" },
      { role: "user", content: "second" },
    ])
  })

  it("stop unsubscribes, ends streaming and drops the placeholder", async () => {
    await useAiStore.getState().sendMessage("hi")
    expect(useAiStore.getState().streaming).toBe(true)
    useAiStore.getState().stopStreaming()
    expect(unlistenFn).toHaveBeenCalledTimes(1)
    expect(useAiStore.getState().streaming).toBe(false)
    expect(useAiStore.getState().messages).toEqual([{ role: "user", content: "hi" }])
  })

  it("stop cancels exactly the running request", async () => {
    await useAiStore.getState().sendMessage("hi")
    const running = currentRequest()
    expect(vi.mocked(tauri.aiCancel).mock.calls).toEqual([])
    useAiStore.getState().stopStreaming()
    expect(vi.mocked(tauri.aiCancel).mock.calls).toEqual([[running]])
    expect(useAiStore.getState().streaming).toBe(false)
  })

  it("ignores chunks that belong to another request", async () => {
    await useAiStore.getState().sendMessage("hi")
    const stale = currentRequest() - 1
    handler!({ payload: { chunkType: "content", content: "old reply", requestId: stale } })
    handler!({ payload: { chunkType: "error", error: "old failure", requestId: stale } })
    emit({ chunkType: "content", content: "new reply" })

    const state = useAiStore.getState()
    expect(state.error).toBeNull()
    expect(state.streaming).toBe(true)
    expect(state.messages[state.messages.length - 1].content).toBe("new reply")
  })

  it("stop during an approved round skips the calls not started yet", async () => {
    await useAiStore.getState().sendMessage("hi")
    emit({ chunkType: "tool_calls", toolCalls: [call("1", "create_site"), call("2", "delete_site")] })
    emit({ chunkType: "done" })
    await vi.waitFor(() => expect(useAiStore.getState().pendingApproval).not.toBeNull())

    // The user presses Stop while the first tool is still running.
    vi.mocked(tauri.aiExecuteTool).mockImplementationOnce(async () => {
      useAiStore.getState().stopStreaming()
      return "RESULT"
    })
    await useAiStore.getState().approveToolCalls()

    expect(vi.mocked(tauri.aiExecuteTool).mock.calls).toEqual([["create_site", "{}"]])
  })
})
