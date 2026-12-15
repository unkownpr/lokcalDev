import { create } from "zustand"
import { listen, type UnlistenFn } from "@tauri-apps/api/event"
import type { LogFile, LogLine } from "@/types/ssl"
import * as tauri from "@/lib/tauri"

interface LogStore {
  files: LogFile[]
  lines: string[]
  selectedFile: string | null
  tailing: boolean
  tailedFile: string | null
  error: string | null
  _unlisten: UnlistenFn | null
  fetchFiles: () => Promise<void>
  readFile: (path: string) => Promise<void>
  startTailing: (path: string) => Promise<void>
  stopTailing: () => Promise<void>
  clearFile: (path: string) => Promise<void>
  setSelectedFile: (path: string | null) => void
}

// Bumped on every start/stop so a start that finishes late can tell it was superseded.
let tailSeq = 0

// The backend tags log-line events with the bare file name, not the path.
const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path

export const useLogStore = create<LogStore>((set, get) => ({
  files: [],
  lines: [],
  selectedFile: null,
  tailing: false,
  tailedFile: null,
  error: null,
  _unlisten: null,

  fetchFiles: async () => {
    try {
      const files = await tauri.logListFiles()
      set({ files })
    } catch (err) {
      set({ error: String(err) })
    }
  },

  readFile: async (path: string) => {
    // A running tail belongs to the file on screen: stop it when another one is opened
    if (get().tailing && get().tailedFile !== path) await get().stopTailing()
    try {
      const lines = await tauri.logReadFile(path)
      set({ lines, selectedFile: path })
    } catch (err) {
      set({ error: String(err) })
    }
  },

  startTailing: async (path: string) => {
    const seq = ++tailSeq
    try {
      // Clean up existing listener first
      const existing = get()._unlisten
      if (existing) {
        existing()
        set({ _unlisten: null })
      }

      await tauri.logStartTailing(path)

      const name = baseName(path)
      const unlisten = await listen<LogLine>("log-line", (event) => {
        if (event.payload.file !== name) return
        set((state) => ({
          lines: [...state.lines, event.payload.line].slice(-1000),
        }))
      })

      // Another start/stop ran while we were awaiting: drop this listener
      if (seq !== tailSeq) {
        unlisten()
        return
      }
      set({ tailing: true, tailedFile: path, _unlisten: unlisten })
    } catch (err) {
      set({ error: String(err) })
    }
  },

  stopTailing: async () => {
    tailSeq++
    try {
      // Clean up listener
      const unlisten = get()._unlisten
      if (unlisten) {
        unlisten()
      }

      await tauri.logStopTailing()
      set({ tailing: false, tailedFile: null, _unlisten: null })
    } catch (err) {
      set({ error: String(err) })
    }
  },

  clearFile: async (path: string) => {
    try {
      await tauri.logClearFile(path)
      set({ lines: [] })
    } catch (err) {
      set({ error: String(err) })
    }
  },

  setSelectedFile: (path) => set({ selectedFile: path }),
}))
