import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

const apiTarget = process.env.VITE_API_TARGET || 'http://localhost:3000';

export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: {
      '/api': apiTarget,
      '/files': apiTarget,
      '/auth': apiTarget,
      '/mcp': apiTarget,
    },
  },
  build: { outDir: 'dist', chunkSizeWarningLimit: 2000 },
});
