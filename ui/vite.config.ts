import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// Dev: `ARIADNE_API=http://127.0.0.1:1337 npm run dev` proxies /api to a running `ariadne dash`.
// changeOrigin is required: the dashboard rejects any Host other than its own loopback origin.
export default defineConfig({
  plugins: [react()],
  base: './',
  server: {
    proxy: { '/api': { target: process.env.ARIADNE_API ?? 'http://127.0.0.1:1337', changeOrigin: true } },
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    sourcemap: false,
    chunkSizeWarningLimit: 1500,
  },
});
