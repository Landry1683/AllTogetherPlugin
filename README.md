# AllTogetherPlugin

Plugin hôte VST3/CLAP et application autonome Windows 11 x64 (Rust + nih-plug) : graphe de nœuds
pour héberger des plugins VST3 et CLAP, router l'audio et le MIDI, afficher leurs interfaces, et
sauvegarder le tout avec le projet du DAW ou dans une session autonome.

## Compilation

Prérequis : Rust stable (`x86_64-pc-windows-msvc`) et Visual Studio Build Tools.

```powershell
cargo build --workspace
cargo test --workspace
cargo xtask bundle together-plugin --release
```

`cargo xtask bundle together-plugin --release` produit dans `target\bundled\` :

- le bundle VST3 standard `AllTogetherPlugin.vst3\Contents\x86_64-win\AllTogetherPlugin.vst3` et sa
  version CLAP `AllTogetherPlugin.clap` ;
- la variante FX `AllTogetherPluginFX.vst3\Contents\x86_64-win\AllTogetherPluginFX.vst3` et sa version
  CLAP `AllTogetherPluginFX.clap` ;
- l'exécutable autonome `AllTogetherPlugin.exe` ;
- l'aide au scan `together-plugin-scan.exe`, copiée dans chaque bundle VST3 et à côté des fichiers
  CLAP / de l'exécutable autonome.

Pour installer les plugins, copier les dossiers `target\bundled\AllTogetherPlugin.vst3` et/ou
`target\bundled\AllTogetherPluginFX.vst3` dans `C:\Program Files\Common Files\VST3`, et/ou copier
`AllTogetherPlugin.clap`, `AllTogetherPluginFX.clap` et `together-plugin-scan.exe` dans
`C:\Program Files\Common Files\CLAP`, puis recharger REAPER (ou le DAW). Sur Windows un fichier
`.clap` n'a pas de dossier de bundle : le scanner doit être placé à côté du `.clap` (ou dans
`%APPDATA%\AllTogetherPlugin`, ou indiqué par `TOGETHER_PLUGIN_SCAN_EXE`). Pour la version autonome,
copier `AllTogetherPlugin.exe` et `together-plugin-scan.exe` dans le même dossier (par exemple
`C:\Program Files\AllTogetherPlugin\`).

Validation :

```powershell
pluginval.exe --strictness-level 5 --validate "target\bundled\AllTogetherPlugin.vst3"
pluginval.exe --strictness-level 5 --validate "target\bundled\AllTogetherPluginFX.vst3"
together-plugin-scan.exe --plugin "target\bundled\AllTogetherPlugin.clap"
together-plugin-scan.exe --plugin "target\bundled\AllTogetherPluginFX.clap"
```

`pluginval` (version JUCE utilisée ici) ne prend en charge que les bundles VST3/AU ; les plugins
CLAP sont vérifiés par le scanner, par `host-cli` (chargement, ports, paramètres et traitement
audio) et par le test manuel dans un DAW CLAP (REAPER, Bitwig, etc.).

## Variantes VST3/CLAP et version autonome

- **Version standard / instrument (`AllTogetherPlugin`)** : exportée en VST3 (sous-catégorie
  `Instrument` seule, identifiant de classe `TogetherHostVst3`) et en CLAP (identifiant
  `com.together.together-plugin`, fonctionnalités `instrument`, `audio-effect` et `utility`) ; le
  scanner la classe `instrument` en VST3 comme en CLAP. Elle sert à héberger des instruments et
  des effets dans le graphe.
- **Variante FX (`AllTogetherPlugin FX`)** : strictement les mêmes fonctions que la version standard,
  mais avec un nom, un identifiant VST3, un identifiant CLAP et des bundles distincts, la
  sous-catégorie VST3 `Fx` seule et les fonctionnalités CLAP `audio-effect` / `utility` (sans
  `instrument`). Le scanner la classe `effect` en VST3 comme en CLAP. Elle est destinée aux DAW
  qui séparent les instruments des effets ; les deux variantes (et les versions VST3/CLAP) peuvent
  être installées côte à côte. Un projet d'une variante ou d'un format ne se rouvre pas
  directement dans l'autre (identifiants VST3/CLAP distincts) : utiliser les presets/export JSON
  pour transférer un patch.
- **Version autonome (`AllTogetherPlugin.exe`)** : même interface et même moteur de graphe que le
  plugin, sans DAW, via le wrapper *standalone* de nih-plug (audio WASAPI/CPAL, MIDI midir, fenêtre
  baseview). La session complète (graphe, modules, macros, états des plugins hébergés) est
  enregistrée automatiquement à la fermeture dans
  `%APPDATA%\AllTogetherPlugin\standalone-autosave.json` et restaurée au lancement suivant ; les
  presets/export JSON de l'interface restent disponibles. Les réglages et le cache de scan sont
  partagés avec le plugin.
  - **Lancement** : double-clic sur `AllTogetherPlugin.exe`, ou en ligne de commande. `--help` liste
    les options : `--backend auto|wasapi|jack|dummy`, `--output-device`, `--input-device`,
    `--midi-input`, `--midi-output`, `--sample-rate` (48000 par défaut), `--period-size`,
    `--dpi-scale`, `--tempo` (120 par défaut), `--timesig-num`, `--timesig-denom`.
  - **Périphériques** : par défaut, la sortie audio du système est ouverte en WASAPI partagé et
    aucune entrée audio n'est connectée (pour éviter tout larsen) ; utilisez `--input-device` pour
    traiter une entrée audio et `--midi-input` pour jouer un instrument hébergé. `--output-device`
    et `--midi-output` choisissent les périphériques de sortie. Le sidechain du DAW n'existe pas
    en autonome (le backend CPAL ne gère pas les entrées auxiliaires).
  - **Période WASAPI** : le backend CPAL de nih-plug plante si Windows livre un bloc plus grand
    que la période demandée (par exemple 512). L'exécutable utilise donc par défaut une période
    sûre — 2048 échantillons à 48 kHz, augmentée avec la fréquence demandée — et relève les
    valeurs `--period-size` trop petites avec un avertissement au lieu de laisser le thread audio
    planter.

## Formats et dossiers

- VST3 et CLAP 64 bits (`.vst3`, `.clap`). Les plugins 32 bits ne sont pas pris en charge.
- Jusqu'à 64 bus audio d'entrée et de sortie par plugin (instruments multi-sorties comme HALion
  Sonic ou Kontakt), chaque bus jusqu'à 16 canaux.
- Dossiers standards : `C:\Program Files\Common Files\VST3` et
  `C:\Program Files\Common Files\CLAP`, plus les dossiers ajoutés dans l'onglet de scan.
- Le scan s'exécute hors processus, plugin par plugin, avec cache JSON.

## Interface

- **Rangée de macros** : bouton `Matrix`/`Matrice` bleu et bouton `Learn`/`Apprendre` jaune à
  gauche, boutons `Add a macro`/`Ajouter une macro`, `Panic MIDI` rouge et
  `Capture Thumbnail`/`Capture Miniature` à droite, avec une marge sur les bords ; les boutons de
  macros (Macro 1, Macro 2…) sont centrés dans la largeur disponible et défilent horizontalement
  si nécessaire. La rangée de boutons passe automatiquement en taille compacte quand la colonne
  centrale est étroite.
- **Panic MIDI** : le bouton rouge `Panic MIDI` envoie immédiatement un `Note Off` à chaque note
  encore tenue par les plugins hébergés du graphe (sans bloquer ni allouer dans le thread audio),
  pour libérer une touche restée bloquée.
- Le navigateur de plugins à gauche est redimensionnable ; le bouton `«` de sa rangée d'onglets le
  réduit en barre étroite de 28 px, et le bouton `»` de cette barre le rouvre (la largeur choisie
  est conservée).
- Le navigateur de paramètres à droite fonctionne de la même manière avec `»` pour le réduire et
  `«` pour le rouvrir, en plus du bouton `Paramètres` du pied de page. Cliquer `Paramètres`
  réduit/déplie le panneau tout en conservant la barre latérale avec son chevron `«` pour le
  rouvrir.
- **Réglages** : l'onglet engrenage du navigateur (auparavant « Réglages du navigateur »)
  centralise tous les réglages du plugin : **Langue** (`English` par défaut, `Français`),
  doublons VST3/CLAP, dossiers de classement et rangement de la liste. Le changement de langue
  s'applique immédiatement à toute l'interface (libellés, info-bulles, dialogues, noms de nœuds
  et paramètres des modules, messages d'erreur) et est enregistré dans
  `%APPDATA%\AllTogetherPlugin\browser-settings.json` (`"language": "en"` ou `"fr"`).
- Les nœuds plugin à plusieurs bus audio affichent chaque port dans une grille avec le nom du bus
  fourni par le plugin (ou `Sortie N` / `Entrée N` à défaut) et s'agrandissent automatiquement en
  largeur et en hauteur pour rester lisibles ; les plugins à un seul bus conservent la disposition
  compacte habituelle. Les nœuds `Entrée` et `Sortie` affichent également leurs ports dans cette
  grille libellée (`Main`, `Sidechain`, `MIDI`).
- Pour les plugins à plusieurs sorties (Kontakt, HALion Sonic…), un bouton `Sorties N ▾` dans
  l'en-tête du nœud masque la grille des sorties et réduit le nœud à sa taille compacte ; les
  câbles déjà connectés restent visibles et aboutissent au bord bas du nœud. Un clic sur
  `Sorties N ▸` (ou le menu contextuel « Afficher les sorties ») rouvre la grille pour modifier
  les connexions.
- Les câbles sont dessinés devant les nœuds, avec une opacité de 60 % au repos et 100 % au survol
  ou quand ils sont sélectionnés.
- **Palette de couleurs des macros** : 8 teintes vives (cyan électrique, jaune/orange vif, vert
  néon, rose vif, violet électrique, bleu vif, rouge corail, turquoise) dans le menu contextuel
  d'une macro.
- **Clic droit sur un câble** : le menu affiche les informations de connexion (nœud et port de
  `Sortie` → nœud et port d'`Entrée`, type Audio/MIDI), un **volume de câble** réglable de
  -60 dB à +12 dB (câbles audio uniquement, bouton `Réinitialiser à 0 dB`), un **filtre de canal
  MIDI** (câbles MIDI uniquement : `Tous les canaux` ou un canal de 1 à 16, seuls les événements
  de ce canal passent par le câble) et la suppression du câble. La molette de la souris fait
  défiler la liste des canaux MIDI sans zoomer le graphe, même quand le pointeur sort du cadre du
  menu. Le gain et le filtre MIDI sont appliqués en direct sur le thread audio (sans
  recompilation), sauvegardés dans le patch (format v9) et annulables avec l'historique.
- **Anti-chevauchement des nœuds** : déplacer un nœud le fait glisser automatiquement vers
  l'emplacement libre le plus proche au lieu de recouvrir un autre nœud ; l'ajout d'un plugin ou
  d'un mixeur et l'agrandissement d'une grille de sorties appliquent la même règle. Les patches
  antérieurs au format v4 dont les nœuds se chevauchaient sont répartis automatiquement au
  chargement.
- **Dupliquer un nœud** : clic droit sur un nœud plugin, mixeur ou module → `Dupliquer le nœud
  (Ctrl+D)`, ou touche `Ctrl+D` sur le nœud sélectionné. La copie reçoit un nom unique, se place
  sur l'emplacement libre le plus proche et reprend tous les réglages : état live du plugin
  (nouvelle instance indépendante), voies et réglages du mixeur, paramètres et état du module.
  L'opération est annulable (`Ctrl+Z` / `Ctrl+Y`) et sauvegardée avec le patch. Les nœuds `Entrée`
  et `Sortie` ne peuvent pas être dupliqués.
- **Fenêtres de plugin toujours au-dessus** : les fenêtres flottantes des interfaces VST3 et CLAP
  hébergées sont créées en style `WS_EX_TOPMOST` (`HWND_TOPMOST`) et restent au-dessus de toutes
  les autres fenêtres, y compris le DAW.
- **Mise en page adaptative** : l'éditeur s'ouvre par défaut en 1280×800, avec une colonne
  centrale garantie d'au moins 360 px ; les navigateurs gauche et droite se réduisent puis se
  replient en barre étroite quand la fenêtre est plus petite, et la barre du haut, la rangée de
  macros et le pied de page s'adaptent pour ne jamais se chevaucher.
- **Palette sombre à accents cyan et orange** : surfaces gris neutre (`#111111`, `#262626`, `#292929`, `#353535`),
  accent cyan `#5cd3ff` (sélection, câbles audio, courbes LFO, contrôles actifs) et orange `#ffb432`
  (onglet actif, enveloppe, MIDI, câbles sélectionnés), textes gris clair. La palette est centralisée
  dans `plugin/src/theme.rs`.

## Macros et matrice

- Chaque patch démarre avec 8 macros ; le bouton `Add a macro`/`Ajouter une macro` de la rangée
  de macros en ajoute autant que nécessaire, le clic droit permet de renommer, supprimer, changer
  la couleur ou réordonner.
- La matrice (bouton `Matrix`) affiche une ligne par assignation source → paramètre et permet de
  tout modifier (source, nœud, paramètre, min, max, courbe linéaire/inversée, activation,
  ajout/suppression), avec recherche et regroupement par macro ou par nœud. Chaque source (macro,
  modulateur ou MIDI CC) peut piloter **jusqu'à 16 paramètres** (`MAX_ASSIGNMENTS_PER_MACRO` dans
  `crates/host-core/src/macros.rs`) ; le bouton `Add Row`/`Ajouter une ligne` remplit la première
  source disponible puis passe à la suivante, et le loader refuse toute 17e assignation sur une
  même source.
- **Assignations MIDI CC** : le bouton vert `Add MIDI CC`/`Ajouter MIDI CC` crée une ligne dont la
  source est un contrôleur MIDI entrant (par défaut CC 1, molette de modulation, puis CC 7, 11 et
  74) ; la liste « Source » de chaque ligne propose aussi les 128 contrôleurs `MIDI CC 0` à
  `MIDI CC 127`. La valeur du CC reçu du DAW (tous canaux, dernier message reçu) est normalisée
  `0..1`, affichée dans la ligne « Valeur actuelle », et pilotée en direct par le moteur audio
  (sans verrou ni allocation) avec le même minimum, maximum, courbe et cumul que les macros et
  modulateurs. Les lignes MIDI CC sont sauvegardées avec le patch et modifiables dans la matrice
  comme les autres.
- **Édition au clavier** : les valeurs numériques cliquables (Minimum/Maximum de la matrice,
  bornes et vélocités des règles du Séparateur MIDI, volume d'un câble audio) s'éditent aussi au
  clavier : cliquez la valeur, tapez le nombre puis `Entrée` (ou cliquez ailleurs pour valider).
  Les flèches Haut/Bas ajustent la valeur en mode édition. La saisie fonctionne dans REAPER et
  dans Ableton Live sur Windows : le crochet clavier bas niveau reconnaît le conteneur du plugin
  lorsqu'Ableton garde le focus sur sa propre fenêtre, et le workaround de focus
  `windows_keyboard_workaround` d'`egui-baseview` redonne le focus clavier à l'éditeur pendant
  qu'un champ egui est actif (aucun fichier `Options.txt` n'est nécessaire).
- Le mode apprentissage (`L`) crée une assignation en cliquant une macro puis en touchant un
  paramètre d'un plugin (interface du plugin hébergé, navigateur de paramètres à droite, ou
  paramètre de sa propre interface) : tous les paramètres automatables exposés par le plugin sont
  reconnus, pas seulement les 32 premiers.
- Un **navigateur de paramètres** à droite (réductible en barre étroite, largeur réglable) liste
  les paramètres automatables exposés par le **nœud sélectionné dans le graphe** (cliquer un
  nœud dans le canvas pour changer la liste ; les paramètres MIDI CC, masqués, en lecture seule,
  bypass ou non automatisables sont exclus). Il propose une recherche arrondie identique à celle
  du navigateur de plugins (sans bouton carré séparé), un filtre par état d'assignation (tous /
  assignés / non assignés) espacé du texte « nœud sélectionné », un en-tête repliable, le compteur
  de paramètres et un bouton `+` (ou un clic sur la ligne en mode `L`) pour assigner directement
  un paramètre à la macro armée.
- **Recent Touched / LastTouched** : les paramètres touchés dans l'interface d'un plugin hébergé
  ou sur les contrôles d'un module intégré sont mémorisés (8 derniers, sans doublon). La
  catégorie `Recent Touched` apparaît en premier dans le navigateur de paramètres, du plus récent
  au plus ancien, et le dernier paramètre touché est mis en évidence (fond et bordure orange).
- **Limite du pool d'automation DAW** : le plugin expose un pool fixe de **16 paramètres**
  (`Macro 1` à `Macro 16`, constante `MACRO_POOL_COUNT` dans
  `crates/host-core/src/macros.rs`). Les 16 premières macros du patch sont automatisables depuis
  le DAW ; les macros au-delà de 16 fonctionnent dans l'interface et le moteur audio, mais ne sont
  pas exposées comme paramètres d'automation du DAW.
- Si plusieurs assignations visent le même paramètre, leurs contributions (chacune dans
  `[min, max]`) s'additionnent puis le résultat est limité à `0..=1`.
- Une ligne dont le nœud ou le paramètre cible a disparu reste dans la matrice avec la mention
  « cible manquante ».

## Modules intégrés (jalon 14)

Le navigateur affiche une catégorie **Modules** en tête de liste (avant les fabricants). Chaque
module s'ajoute au graphe par double-clic ou glisser-déposer, se connecte avec les mêmes ports
audio (bleus) et MIDI (orange) que les plugins, et expose ses paramètres réels aux macros, à la
matrice, au navigateur de paramètres (ainsi qu'aux 32 paramètres génériques P1..P32 du DAW), à
l'apprentissage et à la sauvegarde du projet.

- **LFO** : panneau vertical compact, sur fond gris homogène, sans contrôle `Per-Voice` :
  - liste déroulante `Waveform`/`Forme d'onde` en premier, avec sept formes : formes classiques
    (sinus, triangle, dent de scie montante, dent de scie descendante, carrée/impulsion) et
    formes étendues (Sample & Hold, aléatoire lisse/bruit) ;
  - **visualisation animée de la forme d'onde** : tracé lumineux, remplissage translucide,
    tête de lecture avec triangle, traînée lumineuse derrière la phase courante et point pulsant
    qui suit la valeur instantanée ; rafraîchissement à ~60 i/s tant qu'un modulateur animé est
    affiché ;
  - quatre boutons d'icônes de mode : fréquence libre en Hz, synchronisation tempo, pointé et
    triolets ; le mode tempo affiche la division dans une liste déroulante (de 1 mesure à 1/64,
    avec les variantes pointées et triolets : `1/32`, `1/64`, `1/32.`, `1/64.`, `1/32T`, `1/64T`) ;
  - lignes horizontales réglables `Amount`/`Profondeur` et `Phase`, bouton `Bipolar`/`Bipolaire`
    (unipolaire/bipolaire) et bouton `Note Retrigger`/`Redéclenchement note`.
- **Enveloppe ADSR** : attaque, déclin, maintien, relâchement et courbes réglables, déclenchée par
  les notes MIDI de son entrée ; le nœud affiche la courbe et le niveau courant.
- **Séquenceur pas-à-pas** : modulateur produisant une valeur `0..1` utilisable dans la matrice,
  synchronisé au tempo et à la position du DAW :
  - listes déroulantes `Rate`/`Rythme` (19 divisions, de `1/4` à `1/64` avec pointées et triolets ;
    `1/16` par défaut) et `Direction`/`Direction` (`Forward`/`Avant`, `Reverse`/`Arrière`,
    `Ping-Pong`/`Aller-retour`, `Random`/`Aléatoire`) ;
  - boutons rotatifs `Steps`/`Pas` (1 à 64 pas), `Smooth`/`Lissage` (0 à 100 % : transition
    linéaire entre deux pas sur la fraction choisie du pas) et `Amount`/`Profondeur` (0 à 100 %) ;
  - **éditeur de 64 barres** interactif : clic ou glisser pour dessiner la valeur de chaque pas,
    double-clic pour revenir au motif par défaut ; les pas au-delà de la longueur choisie restent
    programmables mais sont grisés, le pas courant est encadré en blanc et la barre active est
    illuminée ; pied de carte `Pas N/M` ;
  - lecture calée sur la position du transport (re-calage sur les sauts/boucles), mode libre à
    l'arrêt, remise à zéro sur `Panic MIDI`/arrêt de lecture, aucun verrou ni allocation dans le
    thread audio (motif dans des atomiques de taille fixe).
- **Audio Sidechain** : suit le niveau d'une entrée audio externe (bus `Sidechain` du DAW, entrée
  principale) ou interne (sortie d'un plugin ou d'un module) et produit une modulation `0..1`
  utilisable dans la matrice. Entrée stéréo, sans sortie audio (nœud de détection/effet de bord) ;
  paramètres Attaque (0,5 ms à 500 ms), Relâchement (5 ms à 5 s), Gain d'entrée (-60 à +24 dB) et
  Détection (Crête ou RMS) ; affichage du niveau en temps réel dans le nœud.
- **Filtre** : même disposition verticale que le LFO sur fond gris : liste déroulante **Type**
  groupée par familles, **visuel de la réponse en fréquence** (courbe de magnitude calculée en
  direct selon le modèle, la coupure, la résonance et les réglages de caractère, avec repère de
  coupure), lignes horizontales `Cutoff`/`Coupure` et `Resonance`/`Résonance` (saisie clavier,
  `Maj` + glisser fin, double-clic par défaut), puis contrôles contextuels au modèle :
  - **Standards (12 / 24 dB)** : passe-bas, passe-haut, passe-bande, coupe-bande, **Analog**
    (chaleur classique, saturation douce + `Drive`), **Dirty** (grain agressif et saturation
    marquée avec `Drive`), **Ladder** (4 pôles inspiré Moog, résonance expressive et
    auto-oscillation possible, `Drive`), **Digital** (réponse précise/tranchante selon la
    résonance) ;
  - **Multimodes / morphing** : **Notch Blend** (passe-bas + passe-haut formant une encoche au
    centre, profondeur réglable par `Notch blend`, pente 12/24 dB), **BPN** (morphing continu
    band-pass → peak → notch via `BP / Peak / Notch`) ;
  - **Caractère & modélisation** : **Diode** (style TB-303 avec variante `Low shelf` ou
    `Low cut`, résonance saturée et `Drive`), **Formant** (voyelles `A-O-I-E` ou `A-I-U-O`,
    pad **XY** interactif sur le visuel pour le morphing de voyelle et le spread, plus
    `Transpose`), **Comb** (retard court avec feedback/résonance, `Mix` et `Spread` stéréo),
    **Phaser** (4 ou 8 étages avec feedback, variantes `Positive`/`Negative`, `Mix` et
    `Spread`), **Spectral / Custom** (quatre bandes résonantes espacées logarithmiquement,
    forme/tilt et spread dessinés par le pad XY sur le visuel, `Transpose` et `Mix`) ;
  - paramètres lissés et modulables.
- **Utilitaire** : panneau inspiré de l'Utility d'Ableton Live, en deux colonnes `Input`/`Entrée`
  et `Output`/`Sortie` séparées par un filet vertical :
  - **entrée** : boutons de phase indépendants `Ø L`/`Ø G` et `Ø R`/`Ø D`, mode de canal
    (`Stereo`/`Stéréo`, `Left`/`Gauche`, `Right`/`Droite`, `Swap`/`Échange`), largeur stéréo
    `Width`/`Largeur` (0 à 200 %, 100 % par défaut ; 0 % = mono, 200 % = différence gauche/droite
    en opposition de phase), bouton `Mono`, `Bass Mono`/`Basses mono` (basses fréquences
    ramenées au centre), fréquence réglable de 50 à 500 Hz (`120 Hz` par défaut, saisie clavier,
    glisser, double-clic) et bouton `Audition`/`Écouter` (n'écouter que la bande basse pour régler
    la fréquence) ;
  - **sortie** : `Gain` (-60 à +12 dB, 0 dB par défaut), `Balance` (affichage `C`, `L 40`,
    `R 40`), `Mute`, et filtre `DC` (suppression des offsets continus et fréquences subsoniques) ;
  - traitement stéréo sans allocation/verrou, filtre passe-bas d'extraction des basses et filtre
    DC à état préalloué ; les projets v10 et antérieurs conservent leur ancien réglage
    d'inversion de phase en l'appliquant aux deux canaux.
- **Sélecteur de canal MIDI** : mode filtrer (canaux 1 à 16 cochés) ou remapper (canal d'entrée
  vers canal de sortie).
- **Séparateur MIDI** : 1 entrée, 4 sorties à règles (plage de touches, plage de vélocité, canaux,
  types notes / CC / pitch bend) + une sortie « reste » optionnelle ; un NoteOff suit toujours la
  sortie de son NoteOn même si les règles changent pendant la note.
- **Transposeur / vélocité** : transposition en demi-tons et octaves, limites de touches et courbe
  de vélocité.
- **Arpégiateur** : module MIDI (1 entrée, 1 sortie), panneau large inspiré de RandARP sur fond
  gris :
  - **colonne gauche** : listes déroulantes `Rate`/`Rythme` (de `8/1` à `1/128`), `Type`
    (`Normal`, `Dotted`/`Pointé`, `Triplet`), `Note Order`/`Ordre des notes` (18 modes : `As
    Played`, `Up`, `Down`, `Up->Down`, `Up->Down 2`, `Up->Down Oct`, `Up-><-Down`, `Up-><-Down
    Oct`, `Down->Up`, `Down->Up 2`, `Down->Up Oct`, `Down-><-Up`, `Down-><-Up Oct`, `Xross`,
    `Random`, `Random Once`, `Random Oct`, `Random Oct Once`), `Octave Order`/`Ordre des
    octaves` (8 modes : `Up`, `Down`, `Up->Down`, `Up->Down 2`, `Down->Up`, `Down->Up 2`,
    `Random`, `Random Once`) et `Velocity Mode`/`Mode vélocité` (`As Played`, `First`, `Last`,
    `Highest`, `Lowest`, `Average`, `Fixed`) ;
  - **boutons rotatifs** : `Speed`/`Vitesse` (0,25x à 4x ; à 1,00x le pas est synchronisé à la
    grille du DAW, les autres valeurs activent un mode libre), `Octaves` (1 à 5),
    `Velocity`/`Vélocité` (-100 % à +100 %), `Gate` (1 % à 200 %), `Shift`/`Décalage` (-50 % à
    +50 %), `Swing` (0 à 100 %), `Note Prob.`/`Prob. note` (0 à 100 %), plus cinq boutons
    `Random` sous les paramètres correspondants : `Oct. random` (0 à 4 octaves ajoutées),
    `Vel. random`, `Gate random`, `Shift random` et `Swing random` (0 à 100 %) ;
  - **rangée basse** : `Velocity Fixed` (0 à 127), `Transpose` (-36 à +36 demi-tons), `Rest`
    (0 à 16 pas de silence après chaque cycle), cases `Restart`/`Redémarrer` (relance la
    séquence au changement de notes) et `Latch`/`Maintien` (maintient l'accord après relâchement,
    un nouvel accord remplace l'ancien) ;
  - **comportement MIDI** : lecture des accords tenus, synchronisation à la position et au tempo
    du DAW (grille quantifiée ; re-caler sur les boucles/sauts de transport), pas de note avant
    le déclenchement, chevauchement `legato` si `Gate` > 100 %, retard de swing appliqué aux pas
    impairs (avec raccourcissement de la note), notes répétées terminées avant d'être rejouées,
    note-offs garantis au relâchement, au changement de motif, à l'arrêt de la lecture et sur
    `Panic MIDI`, et passage intact des CC / pitch bend / pressions / changements de programme ;
  - saisie clavier (clic simple), glisser, `Maj` + glisser par pas de 1 % et double-clic par
    défaut sur les boutons rotatifs et les champs `Velocity Fixed`, `Transpose`, `Rest` ;
  - aucun verrou ni allocation dans le thread audio (séquence, permutations et notes actives
    vivent dans des tableaux de taille fixe).
- **Matrice** : la colonne « Source » liste les macros, les modulateurs (LFO, enveloppes, séquenceur
  pas-à-pas, Audio Sidechain) et les 128 sources `MIDI CC 0` à `MIDI CC 127` ; le mode
  apprentissage permet d'armer une macro ou un modulateur (sélecteur dans le navigateur de
  paramètres ou clic sur une macro) puis de toucher un paramètre cible.
- **Fond gris homogène** : tous les modules intégrés utilisent le gris du thème global
  (`PANEL_BG`) au lieu du puits noir, avec des zones de visualisation gris clair (`CONTROL_BG`).
- **Visualisation des assignations dans le graphe** : un paramètre de module assigné à une macro
  ou à un modulateur affiche un contour/anneau de la couleur de la source, des pastilles par
  source et, sur les boutons rotatifs, un marqueur de la valeur modulée courante ; l'info-bulle
  indique la ou les sources (« Assigné à : … »).
- **Édition des valeurs des modules** :
  - **clic simple** sur un bouton rotatif, une valeur ou une ligne `Amount`/`Phase`/`Frequency`
    ouvre un champ de saisie au clavier (la valeur affichée est sélectionnée ; `Entrée` ou un clic
    ailleurs valide, `Échap` annule) ; les unités affichées sont acceptées (`%`, `Hz`/`kHz`,
    `s`/`ms`, `dB`, demi-tons, octaves, note MIDI, canal MIDI, virgule ou point décimal) ;
  - **glisser à la souris** règle la valeur normalement ; **`Maj` + glisser** affine par pas
    exacts de **1 %** (un pas tous les 4 px de déplacement, dans les deux sens) ;
  - **double-clic** sur une valeur ou un bouton rotatif remet la valeur par défaut du paramètre ;
  - les champs numériques du séparateur MIDI acceptent déjà la saisie clavier et le double-clic
    réinitialise leurs bornes par défaut.
- **Transport** : le tempo, la signature, la position et l'état lecture/arrêt du DAW sont transmis
  aux modules et aux plugins hébergés (contexte de traitement VST3, événement de transport CLAP).
- **Sauvegarde** : format de patch **v11** (nœuds `module`, paramètres, canaux du sélecteur, règles
  du séparateur, assignations de modulateurs et MIDI CC, pas du séquenceur et arpégiateur) ; les
  projets v6 à v10 restent compatibles, leurs formes d'onde/divisions LFO et types de filtre sont
  convertis automatiquement, leurs anciens paramètres du filtre et de l'Utility reçoivent les
  valeurs par défaut ou migrées (inversion de phase stéréo vers `Ø L` + `Ø R`).

## Sidechain avec le DAW

- Le plugin hôte expose un bus d'entrée auxiliaire stéréo nommé `Sidechain` (canaux 3/4 côté
  REAPER, via le bouton I/O / pin connector du plugin).
- Dans le graphe, le nœud `Entrée` possède deux sorties audio : `1 · Main` (entrée principale du
  DAW) et `2 · Sidechain` (entrée auxiliaire). Reliez `2 · Sidechain` à l'entrée `Sidechain` du
  plugin hébergé (par exemple `2 · Sidechain` de MCCompressor) pour lui envoyer le sidechain.

## Graphe, latence et robustesse

- **Compatibilité VST3** : le backend active explicitement tous les bus audio et événements
  (`IComponent::activateBus`) avant `setActive(true)` ; sans cela, les instruments VST3 tiers
  (Kontakt 8, Surge XT, etc.) ignoraient silencieusement les notes MIDI et ne produisaient aucun
  son.
- **Compensation de latence** : les branches parallèles du graphe sont alignées par des lignes à
  retard préallouées (aucune allocation dans le thread audio) et la latence totale du graphe est
  annoncée au DAW (`set_latency_samples`) et affichée en permanence dans le pied de page
  (« Latence globale : N éch. (X.XX ms) », convertie avec la fréquence d'échantillonnage du DAW).
- **Consommation CPU et RAM** : juste à côté de la latence, le pied de page affiche
  `CPU X.X % | RAM N Mo` (processus du DAW, CPU cumulé sur tous les threads, 100 % = un cœur
  complet ; RAM résidente), rafraîchi toutes les 0,5 s via les compteurs Windows
  (`GetProcessTimes`, `GetProcessMemoryInfo`), sans thread ni appel dans le thread audio. Quand la
  colonne centrale est étroite, les libellés passent en forme compacte (`Lat. N éch.`, `CPU … RAM
  …`) puis la légende Audio/MIDI s'efface pour que rien ne se chevauche.
- **Erreurs de plugins hébergés** : si un plugin renvoie une erreur pendant le traitement, son
  nœud est isolé en pass-through (audio et MIDI) et le reste du graphe continue à fonctionner ;
  les erreurs de chargement ou de configuration sont signalées sans interrompre le graphe actif.
- **Fenêtres des plugins hébergés** : elles sont normalement créées sur le thread chargeur
  (comme les instances de plugins). Si le même module VST3 est déjà chargé par le DAW — par
  exemple un KhordMagnetik (JUCE) présent directement dans un projet Ableton Live — l'éditeur est
  créé sur le thread UI du DAW, afin d'éviter l'interblocage entre le `MessageManager`/toolkit du
  plugin et la fenêtre parente (Ableton Live ne répond plus à l'ouverture de l'éditeur).
