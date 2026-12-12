import path from "node:path";
import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { viteSingleFile } from "vite-plugin-singlefile";

const isSingleFile = process.env.SINGLE_FILE === "1";

function aliasPreviewEntry(): Plugin {
  const desktopBarPath = path.resolve(__dirname, "src/DesktopBarApp.tsx");
  return {
    name: "alias-preview-entry",
    enforce: "pre",
    resolveId(source, importer) {
      if (!isSingleFile || !importer) return null;
      if (
        (source === "./previewEntry" || source === "./previewEntry.tsx") &&
        importer.replaceAll("\\", "/").endsWith("/src/main.tsx")
      ) {
        return desktopBarPath;
      }
      return null;
    },
  };
}

function singleFileProductionSlimming(): Plugin {
  return {
    name: "single-file-production-slimming",
    transform(code, id) {
      if (!isSingleFile || !id.split("?")[0].endsWith(".css")) {
        return null;
      }
      const stripped = code.replace(
        /,\s*url\([^)]+\)\s*format\((["']?)woff\1\)/gi,
        "",
      );
      return stripped === code ? null : { code: stripped, map: null };
    },
  };
}

export default defineConfig({
  plugins: [
    aliasPreviewEntry(),
    react(),
    tailwindcss(),
    singleFileProductionSlimming(),
    ...(isSingleFile ? [viteSingleFile()] : []),
  ],
  server: {
    host: "127.0.0.1",
    port: 3000,
    hmr: process.env.DISABLE_HMR !== "true",
  },
  build: {
    outDir: "dist",
    assetsInlineLimit: 100000000,
    cssCodeSplit: false,
  },
});
