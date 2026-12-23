# Vigie

Petite app macOS native, écrite en Rust, qui montre les serveurs de développement
lancés sur votre Mac, les ouvre et les arrête. Elle vit dans la barre de menus et
dans une fenêtre.

**[vigie.toevenstay.com](https://vigie.toevenstay.com)** · [English](README.md)

## Installer

Il faut un Mac Apple Silicon avec macOS 14.4 ou plus récent.

```sh
curl -fsSL https://vigie.toevenstay.com/install.sh | sh
```

Ou téléchargez [Vigie.dmg](https://github.com/ToEvenStay/vigie/releases/latest/download/Vigie.dmg)
et glissez Vigie dans Applications. L'app n'est pas signée par un compte
développeur Apple payant : macOS bloque la première ouverture d'une copie
téléchargée par le navigateur. Autorisez-la dans Réglages Système, Confidentialité
et sécurité, « Ouvrir quand même ».

## Ce qu'elle fait

- **Voir** : projet, framework, branche Git, port et durée de chaque serveur.
- **Ouvrir** : la bonne adresse dans le navigateur, en http ou en https. On peut
  aussi la copier, ou ouvrir le dossier du projet.
- **Arrêter** : le serveur, ses enfants et ce qui l'a lancé (`npm run dev`,
  superviseur), pour qu'il ne redémarre pas. Jamais le terminal, l'éditeur ou un
  agent de code. Si un lanceur porte plusieurs serveurs (`turbo dev`), seul celui
  qui est choisi s'arrête. Le serveur a 3 secondes pour se fermer proprement.
- **Terminal** : `/Applications/Vigie.app/Contents/MacOS/vigie --list`

Pas de compte, pas de statistiques. Les conteneurs Docker et les serveurs lancés
avec `sudo` ne sont pas affichés.

## Construire

    ./paquet/creer-app.sh     # dist/Vigie.app et dist/Vigie.dmg
    cargo test

Il faut [Rust](https://rustup.rs) et les outils en ligne de commande Xcode.

La page web est dans `site/` : `pnpm dev` pour l'aperçu, `pnpm run deploy` pour la
mise en ligne (c'est la prod).

## Licence

[MIT](LICENSE)
