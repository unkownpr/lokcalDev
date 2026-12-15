import { create } from "zustand"
import { toast } from "sonner"
import type { Site, NginxInfo } from "@/types/nginx"
import * as tauri from "@/lib/tauri"

interface SiteStore {
  sites: Site[]
  nginxInfo: NginxInfo | null
  loading: boolean
  error: string | null
  fetchSites: () => Promise<void>
  fetchNginxInfo: () => Promise<void>
  createSite: (name: string, domain: string, documentRoot: string, phpVersion: string, ssl: boolean, template?: string) => Promise<boolean>
  setupTemplate: (siteId: string, template: string) => Promise<void>
  updateSite: (id: string, data: Partial<Site>) => Promise<void>
  deleteSite: (id: string) => Promise<void>
  installNginx: () => Promise<void>
  startNginx: () => Promise<void>
  stopNginx: () => Promise<void>
  restartNginx: () => Promise<void>
  reloadNginx: () => Promise<void>
}

export const useSiteStore = create<SiteStore>((set, get) => ({
  sites: [],
  nginxInfo: null,
  loading: false,
  error: null,

  fetchSites: async () => {
    set({ loading: true, error: null })
    try {
      const sites = await tauri.siteList()
      set({ sites, loading: false })
    } catch (err) {
      set({ error: String(err), loading: false })
    }
  },

  fetchNginxInfo: async () => {
    try {
      const nginxInfo = await tauri.nginxGetInfo()
      set({ nginxInfo })
    } catch (err) {
      set({ error: String(err) })
    }
  },

  createSite: async (name, domain, documentRoot, phpVersion, ssl, template) => {
    let site: Site | null = null
    try {
      site = await tauri.siteCreate(name, domain, documentRoot, phpVersion, ssl, template)
    } catch (err) {
      const msg = String(err)
      set({ error: msg })
      toast.error("Failed to create site", { description: msg })
      return false
    }

    // Generate SSL certificate if enabled
    let sslActive = ssl
    if (ssl) {
      try {
        await tauri.sslGenerateCertificate(domain)
      } catch {
        // SSL cert failed - disable SSL so the site still works
        sslActive = false
        try {
          await tauri.siteUpdate(site.id, undefined, undefined, undefined, undefined, false, undefined)
        } catch { /* best effort */ }
        toast.warning("SSL certificate could not be generated", {
          description: "Site created without SSL. Install mkcert + Root CA from SSL page first.",
        })
      }
    }

    // Reload nginx to pick up new config
    try {
      await tauri.nginxReload()
    } catch { /* best effort */ }

    await get().fetchSites()

    // Show DNS warning if the entry could not be added
    if (site.dnsWarning) {
      toast.warning("DNS entry could not be added", {
        description: `${domain} could not be resolved. Set up DNS Resolver from the SSL page or add the hosts entry manually.`,
        duration: 8000,
      })
    } else if (sslActive || !ssl) {
      toast.success(`Site "${name}" created`)
    }

    // Fire template setup in background if requested
    if (template && site) {
      get().setupTemplate(site.id, template)
    }
    return true
  },

  setupTemplate: async (siteId, template) => {
    try {
      await tauri.siteSetupTemplate(siteId, template)
      await get().fetchSites()
      toast.success(`${template.charAt(0).toUpperCase() + template.slice(1)} installed successfully`)
    } catch (err) {
      await get().fetchSites()
      toast.error(`${template.charAt(0).toUpperCase() + template.slice(1)} setup failed`, {
        description: String(err),
      })
    }
  },

  updateSite: async (id, data) => {
    // Get old site to detect domain change
    const oldSite = get().sites.find((s) => s.id === id)

    try {
      await tauri.siteUpdate(id, data.name, data.domain, data.documentRoot, data.phpVersion, data.ssl, data.active)
    } catch (err) {
      const msg = String(err)
      set({ error: msg })
      toast.error("Failed to update site", { description: msg })
      return
    }

    // Handle SSL change - only regenerate cert when SSL was toggled on or domain changed
    const newSsl = data.ssl ?? oldSite?.ssl
    const newDomain = data.domain ?? oldSite?.domain
    const sslToggled = data.ssl !== undefined && data.ssl !== oldSite?.ssl
    const domainChanged = data.domain !== undefined && data.domain !== oldSite?.domain
    let sslFailed = false
    if (newSsl && newDomain && (sslToggled || domainChanged)) {
      try {
        await tauri.sslGenerateCertificate(newDomain)
      } catch {
        // Nginx config already points at the missing cert - disable SSL so nginx can still load
        sslFailed = true
        try {
          await tauri.siteUpdate(id, undefined, undefined, undefined, undefined, false, undefined)
        } catch {
          // best effort; the warning below still tells the user SSL is not working
        }
      }
    }

    // Reload nginx
    try {
      await tauri.nginxReload()
    } catch { /* best effort */ }

    await get().fetchSites()
    if (sslFailed) {
      toast.warning("SSL certificate could not be generated", {
        description: "Site updated without SSL. Install mkcert + Root CA from SSL page first.",
      })
    } else {
      toast.success("Site updated")
    }
  },

  deleteSite: async (id) => {
    // Delete site files + nginx config
    try {
      await tauri.siteDelete(id)
    } catch (err) {
      const msg = String(err)
      set({ error: msg })
      toast.error("Failed to delete site", { description: msg })
      return
    }

    // Reload nginx
    try {
      await tauri.nginxReload()
    } catch { /* best effort */ }

    await get().fetchSites()
    toast.success("Site deleted")
  },

  installNginx: async () => {
    try {
      await tauri.nginxInstall()
      await get().fetchNginxInfo()
      toast.success("Nginx installed successfully")
    } catch (err) {
      const msg = String(err)
      set({ error: msg })
      toast.error("Failed to install Nginx", { description: msg })
    }
  },

  startNginx: async () => {
    try {
      await tauri.nginxStart()
      await get().fetchNginxInfo()
      toast.success("Nginx started")
    } catch (err) {
      const msg = String(err)
      set({ error: msg })
      toast.error("Failed to start Nginx", { description: msg })
    }
  },

  stopNginx: async () => {
    try {
      await tauri.nginxStop()
      await get().fetchNginxInfo()
      toast.success("Nginx stopped")
    } catch (err) {
      const msg = String(err)
      set({ error: msg })
      toast.error("Failed to stop Nginx", { description: msg })
    }
  },

  restartNginx: async () => {
    try {
      await tauri.nginxRestart()
      await get().fetchNginxInfo()
      toast.success("Nginx restarted")
    } catch (err) {
      const msg = String(err)
      set({ error: msg })
      toast.error("Failed to restart Nginx", { description: msg })
    }
  },

  reloadNginx: async () => {
    try {
      await tauri.nginxReload()
    } catch (err) {
      set({ error: String(err) })
    }
  },
}))
