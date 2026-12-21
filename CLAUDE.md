# Visora

Lecteur multimédia de bureau en Rust, alternative à VLC.
Le moteur de lecture est construit sur FFmpeg, l'interface sur GPUI.

## Stack

- **Décodage, démuxage** : FFmpeg via `ffmpeg-next` (version alignée sur FFmpeg 9.x). C'est l'essentiel de ce que VLC utilise lui-même pour décoder.
- **Conversion** : `swscale` (vidéo, vers RGBA/BGRA) et `swresample` (audio, vers le format de la carte son), fournis par FFmpeg.
- **Sortie audio** : `cpal`.
- **Interface** : GPUI (le framework de Zed), depuis notre fork, branche `vlc2` de `https://github.com/wiiznokes/gpui` (dépendance git).
- **Écran allumé pendant la lecture** : `keepawake` (GPUI n'empêche que la mise en veille, pas l'extinction de l'écran).
- **Lecteur de dev** (`play`) : `winit` + `softbuffer`, une fenêtre nue sans aucune UI.

## Plateformes

- **Visées** : Linux, Windows et macOS. **Plus tard** : Android.
- Tout choix (dépendance, API système, rendu) doit rester compatible avec ces cibles. Le code propre à une plateforme est isolé derrière `#[cfg(...)]`, avec un repli portable (par exemple le décodage sur CPU).
- **CI** : `.github/workflows/ci.yml` compile et teste sous Linux, Windows et macOS, seulement sur les pull requests. Elle utilise la branche `vlc2` du fork sur GitHub : la pousser avant d'ouvrir la pull request.
- **Fork de GPUI** : accepté si une modification est nécessaire. Garder les patchs petits et isolés, pour pouvoir suivre les nouvelles versions.

## Workspace

```
crates/
  engine/   bibliothèque : moteur de lecture, indépendant de toute UI
  play/     binaire de dev : ouvre un fichier et l'affiche, sans interface
  app/      l'application GPUI
```

Règle d'architecture : `engine` ne dépend d'aucune bibliothèque d'UI ni de fenêtrage.
Il expose des frames décodées horodatées et accepte des commandes. Les front-ends (`play`, puis `app`) ne font qu'afficher et envoyer des commandes.

## Architecture du moteur (modèle `ffplay`)

1. **Thread de démuxage** : lit les paquets du fichier (`format::input`) et les répartit par flux dans des files (vidéo, audio). Pour éviter un interblocage sur les fichiers mal entrelacés, les files ne bloquent pas : le démuxeur fait une pause quand toutes sont assez remplies, ou au-delà d'un plafond en octets (comme `ffplay`).
2. **Thread de décodage vidéo** : paquets → frames → conversion `swscale` → file de frames avec leur PTS (en secondes, via le `time_base` du flux). Avec `Options::gpu_pictures` (l'application, pas `play`), une image décodée par le GPU y reste (`surface.rs`) : pas de conversion. Tant qu'elle est tenue, le décodeur ne peut pas réutiliser sa mémoire, et il n'en a que quelques-unes (`HELD_SURFACES`).
3. **Thread de décodage audio** : paquets → frames → `swresample` → ring buffer lu par le callback `cpal`.
4. **Horloge maîtresse = l'audio** : la position de lecture est déduite de ce que la carte son a réellement consommé. S'il n'y a pas de piste audio, on se rabat sur l'horloge murale (`Instant`).
5. **Présentation** : le front-end demande « quelle frame afficher maintenant ? ». Le moteur renvoie celle dont le PTS correspond à l'horloge et jette les frames en retard.
6. **Commandes** (`play`, `pause`, `seek`) : elles prennent effet au `poll` suivant. Chaque seek ouvre une nouvelle *génération* : paquets, images et sons d'une génération passée sont jetés (`control.rs`). Les threads restent en vie à la fin du fichier, en attente d'un seek.

## Feuille de route

- [x] **Phase 1, première vidéo** : décoder la piste vidéo d'un fichier et l'afficher dans `play` au bon rythme (horloge murale), sans audio.
- [x] **Phase 2, audio + synchro** : sortie `cpal`, horloge audio maîtresse, synchro A/V.
- [x] **Phase 3, contrôle** : pause, seek à l'image près, fin de fichier, reprise après erreur de lecture ou perte de la carte son.
- [x] **Phase 4, UI GPUI** : crate `app`, surface vidéo, barre de contrôle, volume, ouverture de fichiers. Validée sous Linux ; Windows et macOS à vérifier.
- [x] **Phase 5a, décodage matériel** : décodage VAAPI sur le GPU, retour automatique au CPU (`play --no-hw` pour forcer le CPU).
- [x] **Phase 5b, rendu GPU (Linux)** : l'image reste en mémoire GPU, partagée en dma-buf entre VAAPI et Vulkan ; un shader de GPUI fait la conversion YUV→RGB. Retour automatique aux pixels en mémoire centrale si le GPU ou le format ne conviennent pas.
- [ ] **Phase 5c, GPU sous Windows et macOS** : décodage D3D11VA et VideoToolbox, et affichage sans copie (`draw_surfaces` de GPUI est vide sous Windows, déjà fait sous macOS).
- [ ] **Phase 6, fonctionnalités** : sous-titres, choix des pistes, playlists, flux réseau.

Coche les cases au fur et à mesure.

## Prérequis système (Fedora)

```bash
sudo dnf install ffmpeg-free-devel clang pkg-config fontconfig-devel libxkbcommon-x11-devel
```

`ffmpeg-free` ne contient pas les codecs brevetés (H.264, HEVC…). Pour tout lire, il faut installer `ffmpeg` et `ffmpeg-devel` depuis RPM Fusion. Pour décoder le H.264 et le HEVC sur un GPU Intel, il faut aussi `intel-media-driver` (RPM Fusion nonfree).
`clang` est nécessaire à `bindgen` (via `ffmpeg-sys-next`).

## Modifier GPUI

Cloner le fork à côté de ce dépôt (`git clone -b vlc2 https://github.com/wiiznokes/gpui ../gpui`), puis créer `.cargo/config.toml`, ignoré par git :

```toml
[patch."https://github.com/wiiznokes/gpui"]
gpui = { path = "../gpui/crates/gpui" }
gpui_platform = { path = "../gpui/crates/gpui_platform" }
```

Lancer les tests du fork depuis son dossier, avec son propre `target` (ne pas définir `CARGO_TARGET_DIR`). Ne pas supprimer ce `target` après les tests : le recompiler prend plusieurs minutes.

```bash
cd ../gpui && cargo test -p gpui_renderer_wgpu --lib
```

## Commandes

```bash
cargo build                       # tout le workspace
cargo run --release -p app -- <fichier>  # lancer l'application
cargo run -p play -- <fichier>    # lancer le lecteur de dev
just                              # compiler en release
just install                      # installer ce qui est compilé (Linux), dans ~/.local par défaut
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt
```

Avant de considérer une tâche finie : `cargo build`, `cargo clippy --all-targets -- -D warnings` et `cargo test` passent.

## Conventions

- Edition 2024, `resolver = "3"`, dépendances partagées déclarées dans `[workspace.dependencies]`.
- Code, identifiants et commentaires en anglais. Les échanges et ce fichier restent en français.
- Erreurs : `thiserror` dans `engine`, `anyhow` dans les binaires. Pas d'`unwrap()` sur une erreur qui peut arriver à l'exécution (fichier illisible, flux corrompu…).
- `unsafe` est interdit dans le workspace (`unsafe_code = "deny"`). Si un appel FFI direct devient inévitable : `#[allow(unsafe_code)]` local, avec un commentaire `// SAFETY:` qui justifie l'appel. Aujourd'hui, seuls `hw.rs` (VAAPI), `surface.rs` (dma-buf), `color.rs` (norme de couleur) et `demux.rs` (effacement d'une erreur de lecture) en contiennent.
- Concurrence : threads OS et canaux (`crossbeam-channel` ou `std::sync::mpsc`), pas d'async dans le moteur.
- Pour les tests, générer de petits fichiers avec `ffmpeg -f lavfi -i testsrc=...` plutôt que d'ajouter de gros médias au dépôt. Aucun test n'utilise la vraie carte son : `audio/output.rs` en fournit une simulée (`fake`).

## Identité visuelle

Couleurs et logo viennent du système de design de l'application (artifact claude.ai), thème sombre. Aucune couleur en dur dans l'interface : passer par `crates/app/src/theme.rs`.
L'icône source est `assets/linux/io.github.wiiznokes.visora.svg` ; après une modification, régénérer celle de Windows :

```bash
magick -background none -density 384 assets/linux/io.github.wiiznokes.visora.svg -define icon:auto-resize=256,128,64,48,32,24,16 assets/windows/icon.ico
```

## Notes pour Claude

- Le développeur est expérimenté en Rust mais découvre la programmation multimédia : explique les concepts propres au domaine (PTS, time_base, pixel formats, horloge maîtresse…) quand ils apparaissent.
- Compiler avec tous les threads, mais jamais deux compilations en parallèle.
- Après un essai dans `/tmp`, supprimer ses fichiers, surtout les dossiers `target` : `/tmp` est en mémoire vive (tmpfs) sur cette machine.
- Interface : ne pas simuler un bureau pour la tester. Donner au développeur une commande et la liste des points à essayer.
- Avancer phase par phase. Pour une phase ou un changement d'architecture, proposer un plan avant de coder.
