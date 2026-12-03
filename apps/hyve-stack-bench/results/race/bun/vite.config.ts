import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

const apiPort = Number(process.env.API_PORT ?? 4627)
const pagePort = Number(process.env.PAGE_PORT ?? 4628)

// https://vite.dev/config/
export default defineConfig({
  plugins: [react()],
  server: {
    port: pagePort,
    strictPort: true,
    proxy: { '/v1': `http://127.0.0.1:${apiPort}` },
  },
  preview: {
    port: pagePort,
    strictPort: true,
    proxy: { '/v1': `http://127.0.0.1:${apiPort}` },
  },
})
