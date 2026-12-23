<!-- ░░ HEADER ░░ -->
<div align="center">
  <img src="https://capsule-render.vercel.app/api?type=waving&color=0:0d1117,50:38BDF8,100:0d1117&height=110&section=header" width="100%" />

  <h1>Ethone Studio</h1>
  <p><strong>Neuf applications de création gratuites pour Windows — sans abonnement, sans compte, 100 % locales</strong></p>

  <img src="https://readme-typing-svg.demolab.com?font=JetBrains+Mono&size=14&pause=1400&color=38BDF8&center=true&vCenter=true&width=480&lines=Photo+%7C+RAW+%7C+Vectoriel+%7C+Video+%7C+Motion;Mise+en+page+%7C+PDF+%7C+Audio+%7C+Auto-Clip;Rust+2024+natif+pour+Windows+10+%26+11" alt="Ethone Studio" />

  <br/><br/>

  <p>
    <a href="https://studio.ethone.dev">
      <img src="https://img.shields.io/badge/Site-studio.ethone.dev-0d1117?style=for-the-badge&logo=cloudflare&logoColor=38BDF8&labelColor=161b22" alt="Site" />
    </a>
    <a href="https://github.com/Rub19/ethone-studio/releases">
      <img src="https://img.shields.io/badge/Releases-Télécharger-0d1117?style=for-the-badge&logo=github&logoColor=38BDF8&labelColor=161b22" alt="Releases" />
    </a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011-0d1117?style=for-the-badge&logo=windows&logoColor=38BDF8&labelColor=161b22" alt="Windows" />
    <img src="https://img.shields.io/badge/Rust-Edition%202024-0d1117?style=for-the-badge&logo=rust&logoColor=38BDF8&labelColor=161b22" alt="Rust" />
  </p>

  <p>
    <img src="https://skillicons.dev/icons?i=rust,powershell,html,js,css,cloudflare" alt="Stack" />
  </p>
</div>

<br/>

## Aperçu

<table>
  <tr>
    <td width="50%" align="center"><img src="site/public/shots/studio.jpg" alt="Le lanceur" /><br/><sub><b>Le lanceur</b></sub></td>
    <td width="50%" align="center"><img src="site/public/shots/pixel.jpg" alt="Pixel" /><br/><sub><b>Pixel</b></sub></td>
  </tr>
  <tr>
    <td width="50%" align="center"><img src="site/public/shots/lumen.jpg" alt="Lumen" /><br/><sub><b>Lumen</b></sub></td>
    <td width="50%" align="center"><img src="site/public/shots/vector.jpg" alt="Vector" /><br/><sub><b>Vector</b></sub></td>
  </tr>
  <tr>
    <td width="50%" align="center"><img src="site/public/shots/cut.jpg" alt="Cut" /><br/><sub><b>Cut</b></sub></td>
    <td width="50%" align="center"><img src="site/public/shots/motion.jpg" alt="Motion" /><br/><sub><b>Motion</b></sub></td>
  </tr>
  <tr>
    <td width="50%" align="center"><img src="site/public/shots/page.jpg" alt="Page" /><br/><sub><b>Page</b></sub></td>
    <td width="50%" align="center"><img src="site/public/shots/folio.jpg" alt="Folio" /><br/><sub><b>Folio</b></sub></td>
  </tr>
  <tr>
    <td width="50%" align="center"><img src="site/public/shots/sound.jpg" alt="Sound" /><br/><sub><b>Sound</b></sub></td>
    <td width="50%" align="center"><img src="site/public/shots/clip.jpg" alt="Clip" /><br/><sub><b>Clip</b></sub></td>
  </tr>
</table>

<br/>

## La suite Ethone Studio

| Application | Usage principal | Formats Adobe lus |
| :--- | :--- | :--- |
| **Pixel** | Retouche photo et compositing par calques | `PSD`, `ACO` |
| **Lumen** | Développement RAW et catalogue photo | `XMP` (préréglages Lightroom), `CUBE` |
| **Vector** | Dessin vectoriel, logos et typographie | `ASE` |
| **Cut** | Montage vidéo multipiste | Médias `PRPROJ` |
| **Motion** | Animation, titres et effets visuels | — |
| **Page** | Mise en page, magazines et export PDF | `IDML` |
| **Folio** | PDF : lecture, annotation, OCR, signature et organisation | `AI` (compatible PDF) |
| **Sound** | Édition et nettoyage audio | — |
| **Clip** | Replay et auto-clip pour jeux (Valorant, LoL, Fortnite, CS2…) | — |
| **Ethone Studio** | Lanceur unifié : installe, met à jour et ouvre les apps | — |

<br/>

## Installation

Disponibles sur [studio.ethone.dev](https://studio.ethone.dev) et dans les [Releases GitHub](https://github.com/Rub19/ethone-studio/releases) :

- `Ethone-Studio-Setup.exe` : le lanceur, qui installe ensuite les apps de ton choix.
- `<App>-Setup.exe` : une seule app, sans le lanceur.
- `<App>-Web-Setup.exe` : installeur léger qui télécharge la dernière version et vérifie son empreinte SHA-256.

L'installation s'effectue pour ton compte Windows, sans droits administrateur (`/S` pour une installation silencieuse, `--uninstall` pour désinstaller, `--purge` pour effacer les préférences). Les binaires n'étant pas encore signés, Windows SmartScreen peut demander « Informations complémentaires → Exécuter quand même ».

<br/>

## Socle commun

- **`Ctrl+K`** : palette unifiée pour toutes les commandes, outils, looks et réglages, en français.
- **`Ctrl+,`** : préférences (taille d'interface, couleur d'accent, arrondis, historique, options par app).
- **Envoyer vers** : transfert direct des fichiers d'une application à l'autre en un clic.
- **100 % hors ligne** : aucun compte ni cloud obligatoire (le cloud de Clip reste facultatif et désactivé par défaut). L'IA est facultative et locale : retrait de filigrane et remplissage génératif de Pixel (modèle à télécharger à part, environ 7 Go).

<br/>

## Compiler depuis les sources

Prérequis : **Rust 2024 (stable)** sous **Windows 10 ou 11**.

```powershell
# Compiler une application spécifique (ex. pixel)
cargo build --release -p pixel

# Régénérer les icônes depuis studio-ui
cargo run -p studio-ui --example gen_icons
```

| Dossier | Contenu |
| :--- | :--- |
| `apps/` | Paquets des applications (`pixel`, `lumen`, `vector`, `cut`, `motion`, `page`, `folio`, `sound`, `ethone-studio`) |
| `crates/studio-ui` | Thème et composants d'interface partagés |
| `crates/studio-fx` | Effets et traitements visuels partagés |
| `site/` | Site web Cloudflare Workers (`npx wrangler deploy`) |

Une release est publiée automatiquement en poussant un tag `vX.Y.Z` via GitHub Actions (compilation, installateurs et manifeste du lanceur).

<br/>

## Documentation

- [Nouveautés](docs/NOUVEAUTES.md)
- [Feuille de route](ROADMAP.md)
- [Carte des capacités](CAPABILITY-MAP.md)

<!-- ░░ FOOTER ░░ -->
<div align="center">
  <br/>
  <img src="https://capsule-render.vercel.app/api?type=waving&color=0:0d1117,50:38BDF8,100:0d1117&height=80&section=footer" width="100%" />
</div>
