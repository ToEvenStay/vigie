# Vigie

Petite app native pour macOS et Windows, écrite en Rust, qui montre les serveurs
de développement lancés sur votre ordinateur, les ouvre et les arrête. Elle vit
dans la barre de menus (ou la zone de notification), hors du Dock, et dans une fenêtre
si vous préférez.

**[vigie.toevenstay.com](https://vigie.toevenstay.com)** · [English](README.md)

## Installer

**macOS** 14.4 ou plus récent, Apple Silicon :

```sh
curl -fsSL https://vigie.toevenstay.com/install.sh | sh
```

Ou téléchargez [Vigie.dmg](https://github.com/ToEvenStay/vigie/releases/latest/download/Vigie.dmg)
et glissez Vigie dans Applications. L'app n'est pas signée par un compte
développeur Apple payant : macOS bloque la première ouverture d'une copie
téléchargée par le navigateur. Autorisez-la dans Réglages Système, Confidentialité
et sécurité, « Ouvrir quand même ».

**Windows** 10 ou 11, 64 bits : lancez
[Vigie-Setup.exe](https://github.com/ToEvenStay/vigie/releases/latest/download/Vigie-Setup.exe).
L'installation se fait pour votre compte, sans droits administrateur. Il n'est pas
signé non plus : si SmartScreen intervient, cliquez sur « Informations
complémentaires », puis « Exécuter quand même ».

## Ce qu'elle fait

- **Voir** : projet, framework, branche Git, port, mémoire et durée de chaque
  serveur.
- **Ouvrir** : la bonne adresse dans le navigateur, en http ou en https. On peut
  aussi la copier, ouvrir le dossier du projet, ou revenir au terminal ou à
  l'éditeur d'où il a été lancé.
- **Arrêter** : le serveur, ses enfants et ce qui l'a lancé (`npm run dev`,
  superviseur), pour qu'il ne redémarre pas. Jamais le terminal, l'éditeur ou un
  agent de code. Si un lanceur porte plusieurs serveurs (`turbo dev`), seul celui
  qui est choisi s'arrête. Sur macOS, le serveur a 3 secondes pour se fermer
  proprement. Sous Windows il est coupé aussitôt : Ctrl+C toucherait aussi votre
  terminal.
- **Lancer** : un clic sur l'étoile d'un serveur le garde en haut de la liste, en
  marche ou non, et permet de le lancer d'un clic. On peut aussi ajouter le dossier
  d'un projet : Vigie trouve sa commande habituelle (scripts de `package.json`, Django,
  Rails, Cargo…), modifiable sur macOS. Elle s'exécute dans ce dossier, dans un
  terminal, où l'on lit ses messages. Si cette commande lance plusieurs serveurs
  (`turbo dev`), chacun a sa ligne dès qu'ils ont tourné ensemble, pour le lancer et
  l'arrêter seul.
- **Relancer** : un serveur arrêté depuis Vigie peut repartir avec la même
  commande, dans un nouveau terminal. Les variables définies à la main
  ne sont pas reprises.
- **Discrète** : sur macOS, un clic sur l'icône ouvre la liste complète, un clic droit les
  options. Vigie n'apparaît dans le Dock que si vous l'activez.
- **Terminal** : `/Applications/Vigie.app/Contents/MacOS/vigie --list`, ou
  `%LOCALAPPDATA%\Programs\Vigie\vigie.exe --list`

Pas de compte, pas de statistiques. Les conteneurs Docker, les serveurs dans WSL
et ceux lancés avec `sudo` ou en administrateur ne sont pas affichés.

## Construire

    cargo test
    ./paquet/creer-app.sh                       # macOS : dist/Vigie.dmg
    ./paquet/windows/creer-installateur.ps1     # Windows : dist/Vigie-Setup.exe

Il faut [Rust](https://rustup.rs), avec les outils en ligne de commande Xcode sur
macOS, ou le SDK Windows et [Inno Setup 6](https://jrsoftware.org/isinfo.php) sous
Windows. À chaque envoi, GitHub installe et essaie la version Windows
([`essai.ps1`](paquet/windows/essai.ps1)).

La page web est dans `site/` : `pnpm dev` pour l'aperçu, `pnpm run deploy` pour la
mise en ligne (c'est la prod).

## Licence

[MIT](LICENSE)
