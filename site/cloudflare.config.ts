import { defineConfig } from "cf/config";

// Page de Vigie : des fichiers statiques, aucun code serveur.
export default defineConfig({
	worker: {
		name: "vigie",
		compatibilityDate: "2026-12-16",
		assets: { notFoundHandling: "404-page" },
		domains: ["vigie.toevenstay.com"],
		// Seulement sur ce domaine : ni adresse workers.dev, ni aperçus.
		workersDev: false,
		previewUrls: false,
	},
});
