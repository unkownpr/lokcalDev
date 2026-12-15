export function getSiteUrl(domain: string, ssl: boolean, port: number, sslPort: number): string {
  if (ssl) return `https://${domain}${sslPort === 443 ? "" : `:${sslPort}`}`
  return `http://${domain}${port === 80 ? "" : `:${port}`}`
}
