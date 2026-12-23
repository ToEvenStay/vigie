# Vigie

Petite app macOS native, en Rust, qui montre les serveurs de développement en
cours, ouvre leur URL et les arrête. Barre de menus et fenêtre, dans un seul
processus, sans webview.

## Utiliser

- **Icône de la barre de menus** : nombre de serveurs en cours. Le menu permet
  d'ouvrir, de copier l'adresse, d'ouvrir le dossier ou d'arrêter chaque serveur.
- **Fenêtre** : s'affiche au lancement, ou par « Afficher la fenêtre ». La fermer
  laisse Vigie dans la barre de menus.
- **Terminal** : `vigie --liste`.

## Construire

    ./paquet/creer-app.sh     # produit dist/Vigie.app
    ~/.cargo/bin/cargo test

Rust est installé dans `~/.cargo`, hors du `PATH` par défaut.

## Ce qui est affiché

Les processus de l'utilisateur qui écoutent en TCP et qui sont soit un
interpréteur courant (Node, Bun, Deno, Python, Ruby, PHP, Java…), soit une base
de données connue, soit un binaire lancé depuis un dossier de projet. Les apps
macOS, les agents de code et `adb` sont écartés. Les listes se règlent en haut de
`src/scan.rs`.

Non affichés : les conteneurs Docker et les serveurs lancés avec `sudo`.

## Arrêt

Vigie arrête le serveur, ses enfants et son lanceur (`npm run dev`, superviseur),
sans jamais remonter au terminal, à l'éditeur ou à un agent. Si un lanceur porte
plusieurs serveurs (`turbo dev`), seul celui qui est choisi s'arrête. Le serveur a
3 secondes pour se fermer proprement avant d'être forcé.

## Code

| Fichier | Rôle |
| --- | --- |
| `src/sys.rs` | Lecture des processus et des ports (libproc, sysctl) |
| `src/scan.rs` | Reconnaître, regrouper et nommer les serveurs |
| `src/actions.rs` | Arrêter, trouver l'URL (http ou https), ouvrir |
| `src/app.rs`, `menu.rs`, `window.rs` | Interface AppKit |
