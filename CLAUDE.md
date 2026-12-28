# Visora

Un lecteur multimédia de bureau, alternative à VLC. Le but est de le proposer sous Linux, Windows, macOS et Android ; seul Linux est distribué aujourd'hui (Flatpak).

Écrit en Rust, avec un moteur de lecture construit sur FFmpeg et une interface en [GPUI](https://github.com/zed-industries/zed), le framework de Zed.
Workspace Cargo, edition 2024, resolver 3. La version de Rust est fixée par `rust-toolchain.toml`, avec clippy, rustfmt et les cibles d'Android, que rustup installe tout seul ; la CI l'installe par `rustup toolchain install`. Le Flatpak, sans rustup, prend celle de son SDK (`rust-stable`).

## Organisation des crates

```
crates/
  engine/   bibliothèque : démuxage, décodage, horloge, sortie audio (aucune UI)
  app/      l'application GPUI : fenêtre et contrôles du bureau, interface tactile d'Android (`mobile/`)
  theme/    couleurs et tailles du système de design
  opensubtitles/  bibliothèque : recherche et téléchargement de sous-titres sur OpenSubtitles.com
  updates/  bibliothèque : nouvelles versions de l'application, lues et téléchargées depuis ses releases GitHub
  share/    bibliothèque : la library partagée avec d'autres appareils, et celle des autres lue, sur iroh
packaging/
  flatpak/  manifeste et scripts du Flatpak
  android/  projet Gradle de l'application (module `app`)
```

Le sens des dépendances est strict, ne jamais créer d'arête inverse :

```
app  → engine, gpui, theme, opensubtitles, updates, share, keyring (keyring-core et android-native-keyring-store sous Android), jni et android_logger (Android)
theme → gpui
opensubtitles → ureq
updates → ureq, sha2
share → engine, iroh, tokio, postcard
engine → ffmpeg, cpal, jni et ndk (Android)
```

- `engine` ne dépend d'aucune bibliothèque d'UI ni de fenêtrage. Il expose des frames décodées horodatées et accepte des commandes. Les front-ends ne font qu'afficher et envoyer des commandes.
- Ce qui touche à l'interface sans être propre à `app` va dans un crate commun (`theme`), jamais dans `engine`.

## Stack

- **Décodage, démuxage** : FFmpeg via `ffmpeg-next` (version alignée sur FFmpeg 9.x). C'est l'essentiel de ce que VLC utilise lui-même pour décoder.
- **Conversion** : `swscale` (vidéo, vers RGBA/BGRA) et `swresample` (audio, vers le format de la carte son), fournis par FFmpeg.
- **Sortie audio** : `cpal`.
- **Java, sous Android** : `jni`, pour lire l'intent qui a lancé l'app et donner la JVM à FFmpeg.
- **Images de MediaCodec, sous Android** : `ndk` (`AImageReader`, `AHardwareBuffer`), même version que GPUI.
- **Sous-titres en ligne** : API REST d'OpenSubtitles.com via `ureq` (HTTP bloquant, `rustls`). L'API ne répond à rien sans clé : `VISORA_OPENSUBTITLES_KEY` est lue à la compilation (la CI la donne depuis un secret du dépôt), et au lancement, qui passe avant. Sans elle, la recherche affiche ce qui manque.
- **Mises à jour** (Android, puis Windows) : le crate `updates`, sur `ureq`, lit l'`update.json` de la dernière release (`releases/latest/download/`, jamais une prerelease) ou de la nightly (`releases/download/nightly/`), et télécharge le fichier du système et du processeur en vérifiant sa taille et son SHA-256 (`sha2`). L'installer est l'affaire de l'application.
- **Library partagée** : le crate `share`, sur `iroh` (QUIC chiffré entre deux appareils connus par leur clé publique, retrouvés par la recherche d'adresses de n0) et son runtime `tokio`, sur des threads à lui : le reste de l'application ne voit que des appels qui rendent la main et des `Pending`, à attendre sur n'importe quel exécuteur. Protocole dans `protocol.rs` (ALPN `visora/share/1`, un flux par requête, messages en `postcard`). Le serveur ne laisse entrer que les clients que son utilisateur a acceptés une fois ; le serveur lit et cherche ses dossiers par le `Catalog` que l'application lui donne (`sharing/catalog.rs`, sur `library/listing.rs`), pour que les clients voient ce que montre sa library ; un client ne nomme jamais un chemin absolu (`RelPath`), et ce qui sort d'un dossier de la library, même par un lien, est refusé.
- **Corbeille** (sous-titres jetés depuis le panneau) : `trash`, ou le portail de corbeille via `ashpd` dans un sandbox (Flatpak), où `trash` remplirait une corbeille invisible (`trash.rs`). Rien sous Android, où elle appartient au `MediaStore`.
- **Compte OpenSubtitles** : `keyring` garde le mot de passe dans le trousseau du système (Secret Service, Gestionnaire d'identification, Trousseau) ; jamais dans un fichier, sous un nom propre à chaque app, et à part pour une build de debug (`Channel::keychain_service`). Sous Android, où `keyring` n'a pas de trousseau, ce sont `keyring-core` et `android-native-keyring-store` (préférences chiffrées de l'app).
- **Encodage des vieux sous-titres** : `chardetng` (le deviner) et `encoding_rs` (le convertir).
- **Interface** : GPUI, depuis notre fork (voir « Modifier GPUI »).
- **Vignettes en cache** : `image` (JPEG seulement).
- **Fichiers de l'application** : `zconf` (JSON, toute modification est écrite) et `dirs` (dossiers de chaque système).
- **Ligne de commande** : `clap` (`derive`).
- **Langue de l'utilisateur** (sous-titres par défaut) : `sys-locale`.
- **Instance unique** : `interprocess` (socket Unix, ou tube nommé sous Windows).
- **Écran allumé pendant la lecture** : `keepawake` (GPUI n'empêche que la mise en veille, pas l'extinction de l'écran). Rien sous Android, où ce serait à la fenêtre (`FLAG_KEEP_SCREEN_ON`).

## Architecture du moteur (modèle `ffplay`)

1. **Thread de démuxage** : lit les paquets du fichier (`format::input`) et les répartit par flux dans des files (vidéo, audio). Pour éviter un interblocage sur les fichiers mal entrelacés, les files ne bloquent pas : le démuxeur fait une pause quand toutes sont assez remplies, ou au-delà d'un plafond en octets (comme `ffplay`).
2. **Thread de décodage vidéo** : paquets → frames → conversion `swscale` → file de frames avec leur PTS (en secondes, via le `time_base` du flux). Avec `Options::gpu_pictures`, une image décodée par le GPU y reste (`surface/`) : pas de conversion. Tant qu'elle est tenue, le décodeur ne peut pas réutiliser sa mémoire, et il n'en a que quelques-unes (`HELD_SURFACES`). Sous Linux, elle est partagée en dma-buf (`surface/dma_buf.rs`). Sous Android, le GPU est celui de MediaCodec (`mediacodec.rs`) : des décodeurs à part de FFmpeg, qui rendent leurs images en mémoire (`Accel` dit lequel décode), ou les dessinent dans la fenêtre d'un `AImageReader` qui les rend en `AHardwareBuffer` (`surface/hardware_buffer.rs`). Leur format est souvent propre au téléphone. Le plus souvent, GPUI ne les dessine pas : il efface leur place, et le compositeur d'Android les montre lui-même sur une couche sous la fenêtre (`ASurfaceControl`, comme VLC), souvent sur un plan d'overlay de l'écran, d'après leur `DataSpace` (`GpuSurface::data_space`) ; la `SurfaceView` de GPUI est donc translucide (`MainActivity.createSurfaceView`). Tant que rien d'autre ne suit l'image ou la position (contrôles masqués, pas de stats, plein écran), le lecteur ne redessine pas la fenêtre : il donne chaque image à la couche par `Window::present_surface_frame` (`present_alone`). Quand l'utilisateur change les couleurs, GPUI les convertit sur le GPU. Ceux que son pilote Vulkan refuse (le 10 bits compressé de Qualcomm sur un Adreno 630) sont d'abord copiés en RGBA par OpenGL ES, chargé seulement à ce moment-là. Si GLES ne le peut pas non plus, GPUI les refuse, et le lecteur appelle alors `stop_gpu_pictures`, qui rouvre le décodeur en copie à la position courante. L'orientation et les couleurs choisies (`look.rs`) sont appliquées ici aux pixels, et par le shader de GPUI aux surfaces.
3. **Thread de décodage audio** : paquets → frames → `swresample` → ring buffer lu par le callback `cpal`. Seule la piste choisie est décodée : en changer est un seek à la position courante, où le thread prend le nouveau décodeur (`audio::Change`). Sans piste, la carte joue du silence et reste l'horloge. Avec un délai (`set_audio_delay`), le son et l'image ne se lisent plus au même endroit du fichier : un second démuxeur, qui ne lit que le son, prend le relais (`Feed::Elsewhere`). Le mode stéréo, le mode nuit (`audio/dynamics.rs`), l'égaliseur (`audio/equalizer.rs`) et le volume sont appliqués dans le callback, donc entendus tout de suite, à toute vitesse et à rebours. Chaque changement est étalé sur un buffer pour ne pas claquer, et un limiteur évite la saturation quand le son est amplifié.
4. **Thread de sous-titres** (`subtitles/`) : décode toutes les pistes texte, affichées ou non, ce qui rend le changement de piste immédiat. FFmpeg les convertit en ASS, dont on ne garde que le texte, le gras et l'italique. Les répliques restent valables après un seek : elles ignorent les générations. Leurs paquets sont trop rares pour rythmer le démuxeur (`Route::paced`). Les fichiers externes sont lus en entier et convertis en UTF-8.
4 bis. **Fichiers distants** (`Location::Remote`) : FFmpeg les lit par un `AVIOContext` (`StreamIo` de `ffmpeg-next`, sans `unsafe`) sur un `RemoteFile` que donne le front-end (le crate `share`), un lecteur par ouverture. Toute ouverture reçoit le `Control` du lecteur : FFmpeg abandonne une lecture qui attend dès que le lecteur s'arrête, sinon le fermer bloquerait l'interface. Un `RemoteReader` qui attend rend donc `Interrupted` au moins toutes les 100 ms.
5. **Horloge maîtresse = l'audio** : la position de lecture est déduite de ce que la carte son a réellement consommé. S'il n'y a pas de piste audio, on se rabat sur l'horloge murale (`Instant`).
6. **Présentation** : le front-end demande « quelle frame afficher maintenant ? ». Le moteur renvoie celle dont le PTS correspond à l'horloge et jette les frames en retard.
7. **Commandes** (`play`, `pause`, `seek`) : elles prennent effet au `poll` suivant. Chaque seek ouvre une nouvelle *génération* : paquets, images et sons d'une génération passée sont jetés (`control.rs`). Les threads restent en vie à la fin du fichier, en attente d'un seek.
8. **Allure** (`pace.rs`) : vitesse et sens. Changer la vitesse n'est pas un seek : le thread audio la lit dans `AudioShared` entre deux blocs, et étire le son à partir de là sans en changer la hauteur (`audio/stretch.rs`, filtre `atempo`). Chaque `Anchor` porte sa vitesse : l'horloge suit celle du son entendu, après ce que le ring buffer contenait déjà (jusqu'à 0,5 s). À rebours, le démuxeur ne lit rien : les threads vidéo (`backward.rs`) et audio (`audio/backward.rs`) relisent chacun le fichier par segments, du dernier au premier, dont la mémoire est bornée. Le son reste l'horloge, qui recule. `Queued::due` est croissant dans les deux sens.

## Architecture de l'application

- `shell.rs` : la vue racine. Place le lecteur et la library selon `Screen`, reçoit le clavier, les fichiers déposés et les commandes du menu. Les deux autres vues ne se connaissent pas : elles lui envoient des événements (`PlayerEvent`, `LibraryEvent`).
- `view.rs` : le lecteur, en grand ou en miniature (`Placement`).
- `panel.rs` : le panneau au-dessus de la vidéo et ses onglets : options de lecture (`playback.rs`), pistes (`tracks.rs`).
- `preferences/` : la page des réglages, une carte au-dessus de la fenêtre : `pages.rs` (ce que contient chaque page), `quantity.rs` (les réglages qui sont des nombres), `graph.rs` (l'égaliseur et sa courbe, calculée par le moteur), `undo.rs` (annuler dans l'égaliseur). Elle ne fait que modifier `Settings` : le lecteur l'observe et applique ce qui change. Le panneau rapide y mène, sur la page de l'onglet ouvert.
- `track_choice/` : les pistes jouées quand rien n'a été choisi pour un média (VO, sous-titres dans les langues du système sauf si le son est déjà dans la première, pistes intégrées avant les fichiers). `variant.rs` : les variantes régionales (`fr-CA`, `pt-BR`…) ; `title.rs` : ce que dit le titre d'une piste. `view.rs` ne fait qu'appliquer le résultat.
- `online_subtitles/` : les sous-titres cherchés sur OpenSubtitles, à la demande seulement (le nom et le hash du fichier sont envoyés). `guess.rs` : le titre, la saison et l'épisode d'après le nom du fichier ; `rows.rs` : la section « Online Tracks » sous les pistes externes : le résumé de la requête (`Request` : titre, saison, épisode, hash ; les langues sont un réglage, `search_languages`), la loupe, puis les résultats. `request_form.rs` : la popup qui modifie la requête, ouverte depuis le résumé ; la recherche est relancée à sa fermeture si la requête a changé. `account.rs` : le compte de l'utilisateur, facultatif (nom dans `state.json`, mot de passe dans le trousseau, session ouverte au premier téléchargement et rouverte quand elle expire). `sign_in.rs` : la popup pour se connecter, ouverte depuis le panneau ou les réglages. Dans ces popups, Entrée et Tab passent au champ suivant (`TextField::followed_by`). Les résultats sont triés par langue, dans l'ordre choisi (numérotées dans leur menu), puis hash, traduction humaine, téléchargements. Le fichier téléchargé est écrit dans le dossier `Subs` de la vidéo (`Subs/film.fr.srt`), ou dans celui du cache qui le remplace (voir `subtitle_files.rs`).
- `track_sources.rs` : l'entité `TrackSources`, gardée par le lecteur du bureau et par celui d'Android, qui possède les sous-titres venus d'ailleurs que le média : lire un fichier, relire ceux d'à côté, chercher et télécharger sur OpenSubtitles. Elle ne touche pas au `Player`, que garde le lecteur : elle lui envoie des événements (`SourcesEvent` : fichiers lus à prendre avec `take_read`, piste choisie, téléchargement à retenir). Les lignes du panneau (`tracks.rs`, `online_subtitles/rows.rs`) sont rendues dans son contexte. `Input` dit ce que l'utilisateur a pour agir : sans clic droit (`Touch`, Android), une piste n'a pas de menu. Les menus (`menu.rs`) s'ouvrent dans toute vue qui implémente `MenuHost` : le `Shell` du bureau et celui d'Android, au-dessus de leur popup : fermer un menu laisse la popup ouverte.
- `subtitle_files.rs` : où écrire un sous-titre pour qu'il soit retrouvé avec la vidéo, sans jamais remplacer un fichier (`write_new`). Un téléchargement, nommé comme elle avec la langue, et un fichier ajouté à la main, copié sous son nom (`keep_with`), vont dans son dossier `Subs`, dans un sous-dossier à son nom pour un épisode d'une série. Faute de pouvoir y écrire (souvent sous Android), ils vont dans le dossier du cache qui le remplace pour cette vidéo, nommé d'après un hash stable de son chemin (`cache_folder`, FNV-1a : celui de la bibliothèque standard change avec Rust), et lu comme un dossier `Subs` à chaque ouverture et rafraîchissement (`found_with`, à la place de `beside`).
- `update.rs` : l'entité `Updater`, qui cherche une version plus récente du même canal (au lancement, au plus une fois par jour si `updates.automatic`, ou à la demande), puis la télécharge dans le cache : toute seule si le système le permet (`UpdaterEvent::Found`), sinon à la demande. Le fichier vérifié attend que l'utilisateur l'installe (`Status::Ready`, `Updater::install`), même au lancement suivant. Le numéro de build comparé est le `versionCode` d'Android, donné par le justfile (`VISORA_BUILD`) ; seules une release et une nightly se mettent à jour, d'après leur variante (`cfg(visora_variant)`). La feature `fake-update` lit à la place celle que sert `just fake-update` sur l'ordinateur (`http://127.0.0.1:8899`, que `adb reverse` amène au téléphone), et la retélécharge à chaque lancement. La date de la dernière vérification et la version remise à plus tard (« Later ») sont dans `state.json`.
- `sharing/` : la library partagée avec d'autres appareils. L'entité `Sharing`, gardée par le `Shell`, démarre le réseau (`share::Node`) la première fois qu'il sert, avec la clé de l'appareil gardée dans le trousseau (`key.rs`, une par profil : deux profils sont deux appareils). `window.rs` : une fenêtre à part, ouverte depuis le menu, pour partager ou arrêter, donner l'id de l'appareil, accepter ou refuser ceux qui demandent, et oublier ceux qu'on a laissés entrer (retenus dans `state.json`). `add_device.rs` : la popup qui ajoute un appareil par son id, pour lire sa library (retenus dans `state.json`).
- `keychain.rs` : le trousseau du système, commun au compte OpenSubtitles et à la clé de l'appareil.
- `popup.rs` : la carte d'une popup et son grand bouton, communs aux popups d'OpenSubtitles et des mises à jour.
- `options.rs` : les lignes communes au panneau et à la page des réglages, pour toute vue qui implémente `Form` (valeurs à taper, menus) et `Drags` (curseurs, `controls.rs`).
- `motion.rs` : les animations, toutes coupées par un seul réglage. `appear` et `rise` pour ce qui apparaît, `Presence` pour ce qui doit rester dessiné pendant qu'il disparaît, `Glide` pour la vidéo qui passe d'une place à une autre.
- `equalizer.rs` : les préréglages de l'égaliseur.
- `window_bounds.rs` : où ouvrir la fenêtre, là où elle a été fermée.
- `channel.rs` : l'app compilée, la stable ou la nightly (`Channel`), qui a son nom, son id, son icône jaune, ses dossiers et son compte OpenSubtitles, pour s'installer à côté de la stable.
- `pip.rs` : la vidéo seule dans une petite fenêtre au-dessus des autres. La fenêtre principale est fermée pendant ce temps, puis rouverte : le `Shell` et ses vues sont gardés, et `attach` les rebranche sur la fenêtre qui existe (événements, minuteurs, images du GPU préparées pour elle).
- `visualizer.rs`, `statistics.rs` : ce qui se dessine sur la vidéo à la demande. Le son vient de `Player::sound`, aligné sur ce qui est entendu.
- `store.rs` : des données et leur fichier JSON (`Store`, sur `zconf`). `update` est le seul moyen de les modifier, et écrit toujours le fichier, depuis un thread : l'interface n'attend jamais le disque. Les vues les partagent par `Entity` et les modifient avec `store::update`, qui prévient celles qui observent.
- `instance.rs` : une seule application à la fois, car chacune réécrit ses fichiers en entier. La première tient un verrou dans le dossier d'état ; les suivantes lui envoient leur fichier par un socket et se ferment. Si elle ne répond pas, la nouvelle s'ouvre sans rien enregistrer (`Access::ReadOnly`).
- `state.rs` : ce que l'application retient sur cette machine (dossiers de la library, positions de lecture de `history.rs`, pistes et options choisies pour chaque vidéo de `choices.rs`, queue, bookmarks, place de la fenêtre, volume, compte OpenSubtitles), dans un seul `state.json`. `~/.local/state/visora` sous Linux, le dossier local de l'application ailleurs.
- `settings.rs` : ce que l'utilisateur choisit et voudrait retrouver sur une autre machine (tout ce que montre `preferences/`), dans `settings.json`, dans le dossier de configuration.
- `paths.rs` : ces dossiers. En debug, ce sont `state/`, `settings/` et `cache/` dans `debug/`, à la racine du dépôt, ignoré par git. Un profil (`--profile b`, `Profile` : un nom de dossier, sans `/`) a les siens, dans `profiles/b/` de ce dossier, avec son propre verrou d'instance : il tourne à côté des autres, son nom dans le titre des fenêtres. Le trousseau leur reste commun.
- `lists/` : le panneau à droite de la vidéo (`view.rs`), avec la queue (`queue.rs`), les bookmarks de chaque média et ses chapitres. Lire un média depuis l'extérieur amène ses voisins dans la queue (`series.rs` les reconnaît à leur nom) et remplace la série précédente, mais garde ce que l'utilisateur a ajouté (`Origin`). Le `Shell` choisit le prochain média, en sautant les fichiers disparus.
- `text_field.rs` : le champ de texte. GPUI n'en a pas, seulement les briques et l'exemple `input.rs` dont il s'inspire. Tant qu'il a le focus, les lettres ne sont pas des raccourcis.
- `library/address.rs` : où est une entrée de la library (`Address`) : un chemin de cette machine, un appareil (`Device`, qui contient les dossiers qu'il partage) ou un fichier ou dossier de l'un d'eux (`Remote`). La library ne fait pas de différence pour naviguer : la section Stream est `Place::Devices`, puis des `Place::Folder` comme les autres, lus par `source.rs` sur le disque ou par le `Peer` de l'appareil. Ce qui ne vaut que pour cette machine (historique, sélection, queue, vignettes, recherche, explorateur de fichiers) passe par `Address::local`. Les connexions aux appareils sont dans `Sharing` (`peer`, `link`), communes à la library et au lecteur. Une vidéo distante est lue par `PlayerView::stream`, seule : `PlayerView::media` reste `None` (c'est le fichier de cette machine), donc ni historique, ni choix de pistes, ni queue ; `address` dit ce qui est lu, `has_media` que quelque chose est ouvert.
- `library/` : les dossiers ajoutés (`folders.rs`), la lecture d'un dossier (`listing.rs`), les vignettes (`thumbnails.rs` : faites pour les seules cartes visibles, deux à la fois, gardées en JPEG dans le cache du système) et l'affichage (`view.rs`), en panneau ou en plein espace (`Display`). Sa vue est mise en cache par GPUI (`cached`), car chaque image de la vidéo redessine la fenêtre : tout changement visible doit appeler `cx.notify()`.

## Règles

- **Réutiliser avant de construire.** Regarder d'abord `controls.rs` et `layout.rs` dans `crates/app/src`, et `assets/icons`, et étendre l'existant plutôt que d'écrire un jumeau.
- **Rester portable.** Cibles : Linux, Windows, macOS et Android. Tout choix (dépendance, API système, rendu) doit rester compatible avec elles. Le code propre à une plateforme est isolé derrière `#[cfg(...)]`, avec un repli portable (par exemple le décodage sur CPU).
- **Aucune couleur en dur.** Passer par le crate `theme` (`crates/theme/src/lib.rs`). Couleurs et logo viennent du système de design de l'application (artifact claude.ai), thème sombre.
- **Les icônes passent par la macro `icon!`.** `icon!("volume-high")` embarque `assets/icons/volume-high.svg` à la compilation : un nom faux ne compile pas. Jamais de chemin d'icône lu à l'exécution.
- **Pas d'async dans le moteur.** Threads OS et canaux (`crossbeam-channel` ou `std::sync::mpsc`).
- **Ne jamais bloquer le thread de l'interface.** L'ouverture d'un fichier et tout appel système lent passent par `cx.background_spawn` ou un thread, et le résultat est appliqué dans `update`, terminé par `cx.notify()`. Garder la `Task` dans un champ si une nouvelle demande doit annuler l'ancienne.
- **Pas d'`unwrap()` sur une erreur d'exécution** (fichier illisible, flux corrompu…).
- **`unsafe` est interdit** (`unsafe_code = "deny"`). Si un appel FFI direct devient inévitable : `#[allow(unsafe_code)]` local, avec un commentaire `// SAFETY:` qui justifie l'appel. Aujourd'hui, seuls `hw.rs` (VAAPI), `surface/dma_buf.rs` (dma-buf), `surface/hardware_buffer.rs` (images de MediaCodec), `mediacodec.rs` (décodeur qui dessine dans une fenêtre), `color.rs` (norme de couleur), `aspect.rs` (forme des pixels) et `demux.rs` (effacement d'une erreur de lecture), `streams.rs` (flux à ignorer), `subtitles/decode.rs` (libération des sous-titres décodés), `android.rs` (JVM donnée à FFmpeg), `app/src/mobile.rs` (`#[unsafe(no_mangle)]` du point d'entrée) et `app/src/mobile/java.rs` (l'activité vue par `jni`) en contiennent.
- **Les fichiers générés sont régénérés, jamais modifiés.** L'icône de Windows vient de celle de Linux :
  ```sh
  magick -background none -density 384 assets/linux/io.github.VisoraLab.Visora.svg -define icon:auto-resize=256,128,64,48,32,24,16 assets/windows/icon.ico
  ```
- **N'ajouter que des tests utiles.** Un test se justifie s'il fixe une règle, un cas limite délicat ou un bug qui pourrait revenir, pas s'il répète le code. Générer de petits fichiers avec `ffmpeg -f lavfi -i testsrc=...` plutôt que d'ajouter de gros médias au dépôt. Aucun test n'utilise la vraie carte son : `audio/output.rs` en fournit une simulée (`fake`).

## Conception

- **Le sens est dans les types.** Ce qu'une valeur dit d'elle-même est un type ou un champ, jamais un motif dans un texte ni un `bool` ambigu. Exemples : `Slider::Timeline`, `Source::Surface`. Le texte n'existe qu'aux frontières (fichiers, ligne de commande, système) et y est converti une seule fois.
- **Une seule raison de changer.** `engine` change quand la lecture change, `app` quand l'interface change. Un module a un seul rôle et porte son nom.
- **L'interface est composée d'éléments.** Une fonction qui renvoie un élément suffit pour un usage simple. Dès qu'un élément a des options, en faire une structure `#[derive(IntoElement)]` avec `impl RenderOnce` et des méthodes de construction. Un état qui survit à une frame vit dans une `Entity`.

## Compiler et vérifier

```sh
cargo build                              # tout le workspace
just run <fichier>                       # lancer l'application
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
just                                     # compiler en debug (`just variant=release` : en release, `variant=nightly` : la nightly)
just install                             # installer ce qui est compilé (Linux), dans ~/.local par défaut
just metainfo-check                      # valider le metainfo
just flatpak                             # compiler le Flatpak et l'installer (packaging/flatpak/build.sh)
just android-app                         # compiler l'application pour Android, l'installer sur le téléphone branché (adb), la lancer et suivre ses logs
just android-app-build                   # seulement compiler l'APK, pour chaque processeur de `android-abi`
just android-test                        # lancer les tests unitaires du moteur sur le téléphone, compilés pour son processeur
just android-clippy                      # clippy sur le code compilé pour Android, pour chaque processeur de `android-abi`
just fake-update                         # servir une fausse mise à jour (notes de `[Unreleased]`, fichier : le dernier APK compilé, qui se réinstalle) à l'app compilée avec la feature `fake-update` (`just features=fake-update android-app`), au débit de `--rate` (`100M` par défaut, en octets par seconde), abîmée avec `--damaged` (`crates/updates/examples/serve.rs`)
```

Avant de considérer une tâche finie : `cargo build`, `cargo clippy --all-targets -- -D warnings` et `cargo test` passent.

La CI (`.github/workflows/ci.yml`) compile et teste sur les pull requests. `cache.yml` la relance à chaque push sur `main`, pour que les pull requests trouvent ses caches : GitHub ne leur donne que ceux de leur branche et de `main`. Ses systèmes sont fixés (`ubuntu-26.04`, `fedora:45`…), comme la version de Rust, pour qu'une nouvelle version ne la casse pas d'un coup : les monter à la main. Pour l'instant, la priorité est le Flatpak : elle ne tourne que sous Linux, et ses jobs Windows et macOS sont commentés. Son job Android ne compile que pour x86_64, le processeur de l'émulateur : clippy, l'APK, puis les tests unitaires du moteur dans l'émulateur. FFmpeg y est en cache, et n'est recompilé que si `build.sh` change (`just android-ffmpeg-cache-key`). L'installation d'Android est commune à ses workflows (`.github/actions/setup-android`). `cache.yml` remplit aussi les caches de FFmpeg pour l'ARM, que seules les releases compilent : un tag ne voit que les caches de `main`. L'ARM se vérifie sur un téléphone (`just android-test`). Ne pas chercher à corriger ce qui ne casse que sous Windows ou macOS avant de les réactiver.

## Flatpak

`packaging/flatpak/` contient le manifeste (`io.github.VisoraLab.Visora.yaml`, runtime Freedesktop). FFmpeg y est compilé, comme dans le Flatpak officiel de VLC, car celui du runtime est trop ancien et sans H.264 ni HEVC ; seulement le décodage, avec dav1d pour l'AV1 et VAAPI. Dans le sandbox, l'application est compilée et installée par le justfile (`just variant=release build`, `just variant=release prefix=/app install`). Le SDK a son propre FFmpeg, plus ancien, dans `/usr/lib/<triplet>`, que les build scripts d'autres crates mettent dans les chemins de l'éditeur de liens : `FFMPEG_DIR=/app` et `RUSTFLAGS=-L native=/app/lib` font passer celui de `/app` en premier, et la compilation échoue si le binaire se lie à un autre. `generate-sources.sh` écrit ce qu'il faut à côté du manifeste : un `Cargo.lock` résolu sans le `[patch]` local de GPUI, la liste des crates (`cargo-sources.json`) pour compiler sans réseau, la clé OpenSubtitles et le commit (le sandbox n'a pas de `.git`).

Le workflow `flatpak.yml` le compile pour x86_64 et aarch64 sur les pull requests qui touchent au packaging. Un lancement à la main, ou `release.yml` pour un tag, le publie aussi : un dépôt OSTree signé (secret `FLATPAK_GPG_KEY`), poussé sur la branche `flatpak-repo` de `VisoraLab/Visora-Flatpak` (clé de déploiement `FLATPAK_DEPLOY_KEY`) et servi par GitHub Pages. On l'installe avec `flatpak install --user https://visoralab.github.io/Visora-Flatpak/visora.flatpakref`.

Les versions suivent l'année et le mois : `26.12`, puis `.N` pour la N-ième release suivante du même mois : `26.12.1`, `26.12.2` (au plus 99). Elle est dans le justfile (`version`), pas dans les `Cargo.toml`, qui restent en `0.1.0`. `visora --version` affiche `26.12-release-1a2b3c4` : la version, la variante et le commit, assemblés par `crates/app/build.rs` à partir de `VISORA_VERSION` et `VISORA_COMMIT`, que donne le justfile (`unknown` sans lui). Pour une release : changer `version` dans le justfile, ajouter une entrée en tête des `<releases>` du metainfo, renommer `[Unreleased]` du `CHANGELOG.md` en la version, puis pousser le tag `vAA.MM` (ou `vAA.MM.N`) sur `main`. `release.yml` vérifie d'abord que le tag est la version du justfile et que le `CHANGELOG.md` a sa section (`.github/release-notes.sh`), puis appelle `flatpak.yml` et `android.yml`, et crée la release GitHub : les bundles Flatpak, un APK signé par processeur (`visora-26.12-arm64-v8a.apk`…, comme les bundles Flatpak, `visora-26.12-x86_64.flatpak`), l'`update.json` que lit l'application pour se mettre à jour (`.github/update-manifest.sh` : version, `versionCode`, notes découpées en sections du `CHANGELOG.md`, et lien, taille et SHA-256 de chaque APK), leur `SHA256SUMS`, et la section du `CHANGELOG.md` pour notes.

La variante du justfile (`variant` : `debug`, `release` ou `nightly`) dit ce qui est compilé ; `build.rs` la lit dans `VISORA_VARIANT` et la met dans `--version`. La nightly est une seconde app, compilée en release : `io.github.VisoraLab.Visora.Nightly`, programme `visora-nightly`, version `26.12.1-nightly-1a2b3c4`. Son `.desktop` et son metainfo sont tirés de ceux de la stable par `assets/linux/nightly.sed`, et son manifeste Flatpak par `generate-sources.sh` (ignoré par git). `nightly.yml`, lancé à la main, publie le Flatpak sur la branche Flatpak `nightly` du même dépôt OSTree, poussé avec la stable sur la branche git `flatpak-repo` (`flatpak install --user https://visoralab.github.io/Visora-Flatpak/visora-nightly.flatpakref`), déplace le tag `nightly` sur le commit, et remplace les fichiers de la prerelease du même nom, `update.json` compris, dont les notes sont la section `[Unreleased]` du `CHANGELOG.md`. `android.yml` ne tourne pas sur les pull requests : le job Android de `ci.yml` compile déjà l'APK.

Le `CHANGELOG.md` suit [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) : une ligne par changement visible, en anglais, qui dit ce que l'utilisateur peut faire, sous `[Unreleased]`.

Prérequis sous Fedora :

```sh
sudo dnf install ffmpeg-free-devel clang pkg-config fontconfig-devel libxkbcommon-x11-devel
```

`ffmpeg-free` ne contient pas les codecs brevetés (H.264, HEVC…). Pour tout lire, il faut installer `ffmpeg` et `ffmpeg-devel` depuis RPM Fusion. Pour décoder le H.264 et le HEVC sur un GPU Intel, il faut aussi `intel-media-driver` (RPM Fusion nonfree).
`clang` est nécessaire à `bindgen` (via `ffmpeg-sys-next`).

## Android

`cargo-ndk` compile la bibliothèque de l'application dans `jniLibs/` du module `app` (ignoré par git), puis le `gradlew` de `packaging/android/` assemble et installe l'APK. Les versions sont fixées en double : le NDK dans le justfile (`android-ndk`) et `ndkVersion`, l'API minimale dans le justfile (`android-min-api`) et `minSdk`. Prérequis : le SDK dans `~/Android/Sdk` (ou `ANDROID_HOME`), le NDK 30, `cargo install cargo-ndk`, `meson` pour dav1d, et `nasm` pour FFmpeg et dav1d en x86_64. Ne jamais lancer `cargo clean --target …` sans `-p` : il vide tout `target/`.

FFmpeg et dav1d sont compilés par `packaging/android/ffmpeg/build.sh` (`just android-ffmpeg`), dans `packaging/android/ffmpeg/<abi>/`, ignoré par git : mêmes versions et options que le Flatpak, plus MediaCodec (`--enable-jni --enable-mediacodec`, les décodeurs du téléphone), sans devices ni symboles de débogage. Ils sont statiques, car un APK ne peut pas contenir les noms versionnés (`libavcodec.so.63`) : `engine` active la feature `static` de `ffmpeg-next` sous Android, et son `build.rs` lie ce que `ffmpeg-sys-next` ignore (dav1d, zlib, MediaCodec). `ffmpeg-sys-next` copie FFmpeg dans sa `.rlib` et ne le relit que si `FFMPEG_DIR` change : après avoir recompilé FFmpeg, lancer `cargo clean -p ffmpeg-sys-next --target aarch64-linux-android`. Le NDK 30 refuse une cible sans API, celle que `cargo-ndk` donne à `bindgen` : le justfile la donne par `BINDGEN_EXTRA_CLANG_ARGS_<triple>` (`android-bindgen-args`), avec des tirets, que `bindgen` lit avant celle de `cargo-ndk`. `just android-test` lance les tests unitaires du moteur sur le téléphone ; ses tests d'intégration fabriquent leurs médias avec le programme `ffmpeg`, absent du téléphone. Une URI `content://` est une `Location::Url`, que le protocole `android_content` de FFmpeg ouvre par le `ContentResolver`, en Java (`engine::android::use_java` lui donne la JVM et le contexte).

L'application Android est dans `app`, mais son interface est à part, dans le module `mobile`, car elle sera différente. `app` est une bibliothèque (`lib.rs`, `visora`) : le binaire du bureau (`main.rs`) n'appelle que `visora::run`, et Android charge `libvisora.so`, qui appelle `mobile::android_main`. Tout le code du bureau est aussi compilé sous Android, pour que `mobile` le réutilise (réglages, historique, choix des pistes…) ; ce qu'il n'atteint pas encore n'y est pas signalé comme mort (`allow(dead_code)` dans `lib.rs`). Elle est en GPUI, dont notre fork a un backend Android, `gpui_platform_android` : la boucle d'événements de `android-activity`, la surface wgpu (Vulkan) recréée quand l'app revient à l'écran, les images calées sur la synchro verticale (`AChoreographer`), les insets des barres système, et les touches données telles quelles à GPUI, qui en tire les taps et les défilements. Le bouton retour arrive comme la touche `back` (`gpui_platform::BACK_KEY`). La `GameActivity` la prend toujours au système, même quand GPUI ne la traite pas : quand il n'y a rien à fermer, le `Shell` demande à Android de revenir en arrière (`java::go_back`, `moveTaskToBack`) : l'app passe en arrière-plan sans s'arrêter. Le clavier virtuel tape dans le `TextField` (`window.request_virtual_keyboard()`) : le backend synchronise le texte avec la copie de `GameTextInput` (`text_input.rs`, plages en UTF-16). La fenêtre n'est pas redimensionnée au-dessus du clavier (`onSetUpWindow`, que la `GameActivity` force sinon) : le `Shell` place ses popups au-dessus du clavier, et le lecteur montre la barre d'état pendant la saisie, car le clavier peint sinon une bande claire à sa place. `GameTextInput` valide le champ à l'appui d'Entrée et à son relâchement : `MainActivity.dispatchKeyEvent` jette le relâchement venu du clavier virtuel. Pas encore : presse-papiers. Le justfile la compile pour chaque processeur de `android-abi` (une liste : `just android-abi='arm64-v8a armeabi-v7a' android-app` ; `armeabi-v7a` est l'ARM 32 bits, `x86_64` l'émulateur), un `cargo ndk` par processeur, car chacun a son FFmpeg (`android-engine-env`) ; en debug, c'est une seconde app, « Visora Debug » (`io.github.VisoraLab.Visora.Debug`), à côté de la release, avec une icône violette (`src/debug/res`). Le justfile donne à Gradle `versionName` et `versionCode`, tiré de la version en `AAMMNN` (`26.12` : `261200`, `26.12.1` : `261201`), car Android refuse de remplacer une app par un `versionCode` plus petit : chaque release, celle du mois suivant comprise, doit donner un nombre plus grand. Les releases sont signées par la clé de `VISORA_KEYSTORE` (PKCS12, avec `VISORA_KEYSTORE_PASSWORD` et `VISORA_KEY_ALIAS`), donnée par `android.yml` depuis les secrets du dépôt `ANDROID_KEYSTORE` (le fichier en base64), `ANDROID_KEYSTORE_PASSWORD` et `ANDROID_KEY_ALIAS`. Sans elle, une compilation en release (`variant=release`) échoue ; celle en debug n'en a pas besoin. La nightly (`variant=nightly`, « Visora Nightly », `io.github.VisoraLab.Visora.Nightly`) est signée par une clé gardée dans le dépôt avec son mot de passe (`packaging/android/app/nightly.p12`), pour qu'elle se compile sans secret ; son icône est jaune (`src/nightly/res`) et son `versionCode` est l'heure de son commit, en minutes. Perdre cette clé empêcherait toute mise à jour de l'app installée : elle est gardée hors de GitHub. Elle démarre sur la library (`mobile/library.rs`) : les médias joués récemment en une rangée de cartes, comme la grille du bureau (`library/card.rs`), puis la liste des dossiers de `state.json`. Un dossier montre ce qu'il contient en liste, sous son chemin depuis le stockage du téléphone (`SHARED_STORAGE`), dont chaque dossier s'ouvre d'un tap ; le retour ramène au dossier vu avant, pas au parent. Les dossiers sont lus par leur chemin grâce à la permission des médias (`READ_MEDIA_VIDEO`/`AUDIO`), ce qui réutilise `library/listing.rs` mais cache les fichiers qui ne sont pas des médias (les `.srt` à côté d'une vidéo). Le sélecteur de dossier du système rend une URI de document, que `MainActivity.pathOf` convertit en chemin du stockage partagé. Tout ce que seul Java sait faire passe par `java.rs` : les méthodes de `MainActivity` sont appelées depuis Rust, et ce qui répond plus tard (sélecteur, permission, boutons de la notification) revient par des méthodes natives exportées par `jni::native_method!`. Les fichiers de l'application (`paths.rs`) sont dans le dossier privé de l'app. Le lecteur (`mobile/player.rs`) passe en plein écran immersif, ou en barre au bas de la library (`Placement::Mini`) ; au lancement, le média de la queue y est rouvert en pause, comme sur le bureau. GPUI ne donne que le glissement brut d'un doigt (`TouchDragEvent`), capté dès le toucher, ce qui empêche le tap : `touch_area` (`mobile/touch.rs`) le capte sur une zone, et `gesture.rs` en tire les taps comptés, le doigt tenu immobile (×2 jusqu'à ce qu'il se lève, `Hold`) et les glissements nommés d'après leur départ (luminosité à gauche, volume à droite, au milieu : la queue vers le haut, la réduction vers le bas). Ses tests tournent aussi sur le bureau (`mobile_gesture` dans `lib.rs`). L'appui long vient de GPUI (`LongPressEvent`) : `long_press_area` le prend sur une entrée de la library, qui montre alors ses commandes dans un menu (`menu.rs`, ouvert par le `Shell`), dont « Select More », qui commence une sélection : tant qu'elle n'est pas vide, un tap la modifie au lieu d'ouvrir, et ses commandes sont sous les trois points de l'en-tête. Les boutons par-dessus la vidéo sont `occlude`, pour que la vidéo ne capte pas leurs taps. La luminosité est celle de la fenêtre (rendue au système hors du plein écran), le volume celui des médias du système. Les sous-titres en ligne et les mises à jour demandent la permission `INTERNET` (manifeste). Une mise à jour trouvée s'annonce en haut de la library ; elle est téléchargée en arrière-plan sur un réseau non facturé, hors économie d'énergie et batterie faible (`MainActivity.canDownloadInBackground`, permission `ACCESS_NETWORK_STATE`), sinon depuis sa popup (`mobile/update.rs`), qui en montre les notes et l'installe une fois téléchargée : la permission d'installer des apps (`REQUEST_INSTALL_PACKAGES`, accordée par l'utilisateur dans les réglages du système), puis une session du `PackageInstaller` (`MainActivity.installApk`), qui demande une confirmation à la première, puis plus depuis Android 12, l'app étant celle qui s'est installée. Android vérifie que l'APK a la même clé que l'app installée. Le système tue le processus pour le remplacer : la position est écrite avant. Il ne rouvre l'app qu'après une confirmation, et Android refuse qu'elle ouvre une activité depuis l'arrière-plan : à `MY_PACKAGE_REPLACED`, `UpdatedReceiver` montre une notification en bandeau qui la rouvre, et que `MainActivity` ferme une fois ouverte. Seulement si l'app a marqué juste avant qu'elle s'installait (`UpdatedReceiver.expect`, effacé en cas d'échec), pas pour un APK installé à la main ou par adb. La `MediaSession` (`androidx.media`) montre le média dans la notification et sur l'écran verrouillé, comme MPRIS ; il n'y a pas encore de service au premier plan, donc pas de lecture écran éteint, et une vidéo se met en pause quand l'app passe en arrière-plan, sauf quittée par le bouton retour, qui garde le son. Un tap sur la notification ramène le lecteur en plein écran. La position est écrite dans l'historique toutes les 5 s de lecture, à la pause et en arrière-plan, car Android peut tuer le processus sans prévenir. L'activité est une `GameActivity` (`packaging/android/app`, dont la seule autre classe Java est `UpdatedReceiver`) et non une `NativeActivity`, pour le clavier virtuel à venir : `android-activity` y est compilé avec la feature `game-activity`. Elle quitte le processus quand GPUI s'arrête : GPUI ne peut pas tourner deux fois dans un processus. Mais elle le tue (`Process.killProcess`, `java::kill_process`) au lieu de `std::process::exit`, qui lance les destructeurs des bibliothèques C++ pendant que les threads d'Android tournent encore, et plante ; la position et les fichiers sont donc écrits avant, dans `on_app_quit` du `Shell`.

## Modifier GPUI

`gpui` vient de la branche `visora` du fork `VisoraLab/gpui`, qui contient le backend Android. Le modifier est accepté si c'est nécessaire, avec des patchs petits et isolés pour pouvoir suivre les nouvelles versions. Cloner le fork à côté de ce dépôt (`git clone -b visora https://github.com/VisoraLab/gpui ../gpui`), puis créer `.cargo/config.toml`, ignoré par git :

```toml
[patch."https://github.com/VisoraLab/gpui"]
gpui = { path = "../gpui/crates/gpui" }
gpui_platform = { path = "../gpui/crates/gpui_platform" }
```

Lancer les tests du fork depuis son dossier, avec son propre `target` (ne pas définir `CARGO_TARGET_DIR`). Ne pas supprimer ce `target` après les tests : le recompiler prend plusieurs minutes.

```sh
cd ../gpui && cargo test -p gpui_renderer_wgpu --lib
```

La CI utilise la branche sur GitHub : la pousser avant d'ouvrir la pull request. Le `[patch]` n'est jamais commité.

## Style de code

- Code, identifiants et commentaires en anglais. Les échanges et ce fichier restent en français.
- Tout type ou fonction dont le comportement ne se devine pas à son nom porte un commentaire `///` : à quoi il sert et ce que l'appelant doit savoir, en une ou deux phrases simples.
- Ordre d'un module : `use`, `const`, types, `impl`, fonctions privées, puis `#[cfg(test)] mod tests` à la fin. Les traits utilisés pour leurs seules méthodes sont importés anonymement (`use gpui::Styled as _;`).
- Dans `render`, préférer `.when()`, `.when_some()` et `.map()` aux branchements. Utiliser `let … else` et les retours anticipés.
- Erreurs : `thiserror` dans `engine`, `anyhow` dans les binaires. Messages en minuscules, sous la forme `cannot …`.
- Dépendances partagées dans `[workspace.dependencies]`. `gpui` et `gpui_platform` évoluent ensemble.

## Commits

Conventional Commits, en anglais : `type(scope): description`, à l'impératif, en minuscules, sans point final ni corps. Scopes : `engine`, `app`, `linux`, `windows`, `macos`, `ci`.

## Pull requests

Un titre, une liste et, pour un changement visible, des captures d'écran. Rien d'autre :

```markdown
## Summary

- add subtitle track selection
- keep the volume between two files
```

Une ligne par puce, en anglais, en minuscules, à l'impératif, qui décrit le comportement et non les fichiers. Si le changement modifie un élément existant, montrer avant et après. Un changement invisible n'a pas besoin de capture.

## Notes pour Claude

- Le développeur est expérimenté en Rust mais découvre la programmation multimédia : explique les concepts propres au domaine (PTS, time_base, pixel formats, horloge maîtresse…) quand ils apparaissent.
- Compiler avec tous les threads, mais jamais deux compilations en parallèle.
- Après un essai dans `/tmp`, supprimer ses fichiers, surtout les dossiers `target` : `/tmp` est en mémoire vive (tmpfs) sur cette machine.
- Interface : ne pas simuler un bureau pour la tester. Donner au développeur une commande et la liste des points à essayer.
- Pour une nouvelle fonctionnalité ou un changement d'architecture, proposer un plan avant de coder.
