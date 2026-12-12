# Lecteur IPTV (Windows — 100 % Rust)

Lecteur IPTV natif pour Windows écrit intégralement en **Rust** (`egui` / `eframe` + OpenGL `glow`) avec décodage vidéo accéléré par matériel via **`libmpv`**, conçu pour les serveurs compatibles **Xtream Codes API** (`player_api.php` et liens `get.php`).

## Fonctionnalités

- **Interface 100 % Rust en français** : thème sombre obsidienne, vue scindée (liste latérale masquable + lecteur intégré) et mode plein écran (`F` ou double-clic).
- **Connexion simplifiée** : collez directement une URL `get.php?username=...&password=...` (extraction automatique de l'hôte, du port et des identifiants) ou saisissez vos identifiants manuellement.
- **Catalogue complet & recherche instantanée** : TV en direct (MPEG-TS `.ts`), Films VOD (`.mkv`/`.mp4`), Séries (saisons et épisodes) et Favoris, mis en cache localement dans **SQLite + FTS5** pour filtrer et rechercher plus de 55 000 titres en quelques millisecondes.
- **Moteur `libmpv` zéro-copie GPU** : rendu OpenGL dans un FBO hors-écran avec contrôles HUD translucides superposés, sélection des pistes **Audio** et **Sous-titres**, gestion des redirections HTTP 302 et arrêt propre du flux précédent pour respecter `max_connections = 1`.
- **Vignettes paresseuses & multilingue** : chargement asynchrone des logos de chaînes et affiches avec cache disque local + LRU GPU, et support complet des titres en français, cyrillique et **arabe RTL** (mise en forme contextuelle + `unicode-bidi`).
- **Sécurité** : les mots de passe sont enregistrés dans le **Gestionnaire d'identification Windows** (via la crate `keyring`), jamais en clair sur disque.
- **Mise à jour automatique** : vérification sur **GitHub Releases** (`anthonyMoreira/iptv-player`), barre de progression en temps réel et remplacement à chaud de l'exécutable Windows (`self-replace`).

---

## Installation (binaire prêt à l'emploi)

1. Téléchargez **`iptv-player-windows-x86_64.zip`** depuis la page [Releases](https://github.com/anthonyMoreira/iptv-player/releases).
2. Extrayez l'archive (`iptv-player.exe` + `libmpv-2.dll` doivent rester dans le même dossier).
3. Lancez `iptv-player.exe` et collez votre lien Xtream Codes (`get.php?...`).

---

## Compiler depuis les sources (Windows x64)

### Prérequis
- [Rust (toolchain MSVC `x86_64-pc-windows-msvc`)](https://rustup.rs/) + Visual Studio C++ Build Tools.
- Aucun besoin d'installer LLVM / `libclang` : `libmpv-2.dll` est chargé dynamiquement au runtime via `libloading`.

### Étapes

```powershell
# 1. Télécharger libmpv-2.dll (build LGPL Windows x64)
powershell -ExecutionPolicy Bypass -File .\scripts\fetch-libmpv.ps1

# 2. Compiler en mode release
cargo build --release

# 3. Lancer l'application
.\target\release\iptv-player.exe
```

---

## Raccourcis clavier

| Touche | Action |
| :--- | :--- |
| `Espace` | Lecture / Pause |
| `F` ou double-clic vidéo | Basculer en plein écran |
| `Échap` | Quitter le plein écran |
| `M` | Couper / rétablir le son |
| `←` / `→` | Reculer / avancer de 10 secondes (VOD & Séries) |
| `Page ↑` / `Page ↓` | Chaîne précédente / suivante (TV en direct) |

---

## Architecture

```text
src/
├── main.rs                  # Point d'entrée, options CLI (--smoke-test) et fenêtre eframe/glow
├── xtream/                  # Parseur d'URL get.php, désérialiseurs serde tolérants et client async
├── storage/                 # Cache SQLite + FTS5, Windows Credential Manager (keyring) et cache vignettes
├── player/                  # Bindings FFI dynamiques libmpv-2.dll (libloading) + contrôleur FBO OpenGL
├── updater.rs               # Auto-updater GitHub Releases (semver + zip + self-replace)
└── ui/                      # Interface egui en français, polices Windows, arabe RTL/BiDi et HUD lecteur
```

---

## Tests et publication d'une nouvelle release

```powershell
# Tests unitaires (parseur, désérialisation Xtream, SQLite FTS5 55k titres, arabe RTL,
# auto-updater mocké et décodage MPEG-TS hors ligne via ffmpeg + libmpv-2.dll)
cargo test

# Vérification stricte Clippy
cargo clippy --all-targets -- -D warnings
```

### Publier une nouvelle version (GitHub Actions)

1. Mettez à jour `version` dans `Cargo.toml` (ex. `0.1.1`) et poussez sur `main`.
2. Créez et poussez le tag correspondant :
   ```powershell
   git tag v0.1.1
   git push origin v0.1.1
   ```
3. Le workflow `.github/workflows/release.yml` compile automatiquement la build Windows x64, génère `iptv-player-windows-x86_64.zip`, `iptv-player-windows-x86_64.exe` et `SHA256SUMS.txt`, et publie la release qui sera détectée automatiquement par les installations existantes.
