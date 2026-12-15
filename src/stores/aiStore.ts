import { create } from "zustand"
import { listen, type UnlistenFn } from "@tauri-apps/api/event"
import type { AiMessage, AiStreamChunk, AiToolCall } from "@/types/ai"
import * as tauri from "@/lib/tauri"

interface PendingApproval {
  toolCalls: AiToolCall[]
  round: number
}

interface AiStore {
  messages: AiMessage[]
  streaming: boolean
  error: string | null
  unlisten: UnlistenFn | null
  pendingApproval: PendingApproval | null

  sendMessage: (content: string) => Promise<void>
  executeToolCalls: (toolCalls: AiToolCall[], round?: number) => Promise<void>
  approveToolCalls: () => Promise<void>
  denyToolCalls: () => Promise<void>
  stopStreaming: () => void
  clearMessages: () => void
  cleanup: () => void
}

// Each round executes real actions and costs an API request; stop a model stuck in a tool loop.
const MAX_TOOL_ROUNDS = 8

// Tool calls come from the model and are untrusted: only these run without asking the user.
const READ_ONLY_TOOLS = new Set(["list_services", "list_sites", "list_php_versions", "get_system_info"])

const isEmptyAssistant = (m: AiMessage) => m.role === "assistant" && !m.content && !m.toolCalls?.length

// After an aborted stream: unanswered tool_calls make the history invalid, an empty
// placeholder would be sent as content "".
function dropAbortedReply(messages: AiMessage[]): AiMessage[] {
  const last = messages[messages.length - 1]
  const msgs =
    last?.role === "assistant" && last.toolCalls
      ? [...messages.slice(0, -1), { ...last, toolCalls: undefined }]
      : messages
  return msgs.filter((m) => !isEmptyAssistant(m))
}

// Bumped by stop/clear so a tool round that is still running does not continue the chat.
let epoch = 0
// Each chat request gets a number; the backend stamps it on every chunk, so chunks of
// a stopped or superseded request are ignored.
let requestId = 0

export const useAiStore = create<AiStore>((set, get) => {
  // Streams the model's reply to `history`; tool calls it returns go to executeToolCalls.
  const streamReply = async (history: AiMessage[], round: number) => {
    const myEpoch = epoch
    const myRequest = ++requestId
    const sent = history.filter((m) => !isEmptyAssistant(m))
    set({ messages: [...sent, { role: "assistant", content: "" }], streaming: true })

    let accumulatedContent = ""
    let receivedToolCalls: AiToolCall[] | null = null

    const fail = (error: string) => {
      set((state) => ({ streaming: false, error, messages: dropAbortedReply(state.messages) }))
    }

    const unlisten = await listen<AiStreamChunk>("ai-stream", (event) => {
      const chunk = event.payload
      if (chunk.requestId !== myRequest) return

      switch (chunk.chunkType) {
        case "content":
          accumulatedContent += chunk.content ?? ""
          set((state) => {
            const msgs = [...state.messages]
            const lastIdx = msgs.length - 1
            if (lastIdx >= 0 && msgs[lastIdx].role === "assistant") {
              msgs[lastIdx] = { ...msgs[lastIdx], content: accumulatedContent }
            }
            return { messages: msgs }
          })
          break

        case "tool_calls":
          receivedToolCalls = chunk.toolCalls ?? null
          set((state) => {
            const msgs = [...state.messages]
            const lastIdx = msgs.length - 1
            if (lastIdx >= 0 && msgs[lastIdx].role === "assistant") {
              msgs[lastIdx] = {
                ...msgs[lastIdx],
                content: accumulatedContent || null,
                toolCalls: receivedToolCalls ?? undefined,
              }
            }
            return { messages: msgs }
          })
          break

        case "done":
          set({ streaming: false })
          unlisten()
          set({ unlisten: null })

          if (receivedToolCalls && receivedToolCalls.length > 0) {
            get().executeToolCalls(receivedToolCalls, round)
          }
          break

        case "error":
          fail(chunk.error ?? "Unknown error")
          unlisten()
          set({ unlisten: null })
          break
      }
    })

    // Stopped or cleared while the listener was being registered
    if (myEpoch !== epoch) {
      unlisten()
      return
    }
    set({ unlisten })

    try {
      await tauri.aiChat(sent, myRequest)
    } catch (err) {
      // Stopped or cleared meanwhile: the late failure must not touch the newer state
      if (myEpoch !== epoch) return
      fail(String(err))
      unlisten()
      set({ unlisten: null })
    }
  }

  const runToolCalls = async (toolCalls: AiToolCall[], round: number) => {
    const myEpoch = epoch
    // Keep the input locked while tools run
    set({ streaming: true })
    const { messages } = get()

    const toolMessages: AiMessage[] = []
    for (const tc of toolCalls) {
      // Stopped or cleared: the calls not started yet must not run
      if (myEpoch !== epoch) return
      try {
        const result = await tauri.aiExecuteTool(tc.function.name, tc.function.arguments)
        toolMessages.push({ role: "tool", content: result, toolCallId: tc.id })
      } catch (err) {
        toolMessages.push({ role: "tool", content: `Error: ${String(err)}`, toolCallId: tc.id })
      }
    }

    if (myEpoch !== epoch) return
    const messagesWithTools = [...messages, ...toolMessages]
    set({ messages: messagesWithTools })
    await streamReply(messagesWithTools, round + 1)
  }

  return {
    messages: [],
    streaming: false,
    error: null,
    unlisten: null,
    pendingApproval: null,

    sendMessage: async (content: string) => {
      const { messages, unlisten: prevUnlisten, streaming, pendingApproval } = get()
      // A second listener on "ai-stream" would mix two responses into one message;
      // a user message between tool_calls and their answers would make the history invalid.
      if (streaming || pendingApproval) return

      if (prevUnlisten) {
        prevUnlisten()
      }

      const userMessage: AiMessage = { role: "user", content }
      const updatedMessages = [...messages, userMessage]
      set({ messages: updatedMessages, error: null })
      await streamReply(updatedMessages, 0)
    },

    executeToolCalls: async (toolCalls: AiToolCall[], round = 0) => {
      if (round >= MAX_TOOL_ROUNDS) {
        // Answer every pending call so the history stays valid for the next request
        // (the API rejects assistant tool_calls without matching tool messages).
        const skipped: AiMessage[] = toolCalls.map((tc) => ({
          role: "tool",
          content: "Error: tool round limit reached",
          toolCallId: tc.id,
        }))
        set((state) => ({
          messages: [...state.messages, ...skipped],
          streaming: false,
          error: "Too many consecutive tool calls, stopped",
        }))
        return
      }
      if (toolCalls.some((tc) => !READ_ONLY_TOOLS.has(tc.function.name))) {
        set({ pendingApproval: { toolCalls, round }, streaming: false })
        return
      }
      await runToolCalls(toolCalls, round)
    },

    approveToolCalls: async () => {
      const pending = get().pendingApproval
      if (!pending) return
      set({ pendingApproval: null })
      await runToolCalls(pending.toolCalls, pending.round)
    },

    denyToolCalls: async () => {
      const pending = get().pendingApproval
      if (!pending) return
      const denied: AiMessage[] = pending.toolCalls.map((tc) => ({
        role: "tool",
        content: "Error: the user denied this action",
        toolCallId: tc.id,
      }))
      const history = [...get().messages, ...denied]
      set({ pendingApproval: null, messages: history })
      await streamReply(history, pending.round + 1)
    },

    stopStreaming: () => {
      epoch++
      // Unsubscribing alone leaves the backend streaming into the next reply
      tauri.aiCancel(requestId).catch(() => {})
      const { unlisten } = get()
      if (unlisten) unlisten()
      set((state) => ({ streaming: false, unlisten: null, messages: dropAbortedReply(state.messages) }))
    },

    clearMessages: () => {
      epoch++
      if (get().streaming) tauri.aiCancel(requestId).catch(() => {})
      const { unlisten } = get()
      if (unlisten) unlisten()
      set({ messages: [], streaming: false, error: null, unlisten: null, pendingApproval: null })
    },

    cleanup: () => {
      const { unlisten } = get()
      if (unlisten) unlisten()
      set({ unlisten: null })
    },
  }
})
