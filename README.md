# Nav

Moteur de navigateur natif en Rust.

Le projet vise à terme un moteur léger, mesuré et compréhensible, capable de lire du HTML statique, de construire une représentation interne, de calculer une disposition et de l'afficher. La vision complète et les principes directeurs sont décrits dans [`VISION.md`](VISION.md).

## État actuel

Le dépôt contient un **navigateur minimal utilisable pour les pages statiques**, et, en option expérimentale, pour des pages dont les scripts modifient le DOM avant le rendu : une fenêtre avec barre d'adresse, liens cliquables et historique, au-dessus d'un moteur dont chaque étage reste volontairement limité :

- workspace Cargo ;
- chargement des documents et ressources par URL (`nav-net`) : `http`/`https` (HTTP/1.1 via `ureq`, TLS via `rustls`), `file` (avec index des dossiers), `data` et `about:blank`, redirections, décodage des encodages (BOM, `charset` HTTP, `<meta charset>`, repli UTF-8/windows-1252) ;
- chargement d'un fichier HTML local en UTF-8 strict pour la CLI et les tests (`Page::load`) ;
- DOM minimal en arène (`nav-dom`) avec liens parent/enfants/frères et mutations ;
- parsing HTML5 (`nav-html`) via `html5ever`, avec adaptation vers `nav-dom`, validé sur le corpus `html5lib-tests` de construction d'arbre ;
- sous-ensemble CSS (`nav-css`) : sélecteurs simples, cascade, `style` inline et styles par défaut du navigateur ;
- mesure et rasterisation du texte partagées (`nav-text`) : polices TrueType embarquées (Noto Sans + Noto Sans Mono), métriques communes à la disposition et à la peinture, fallback bitmap 5x7 déterministe ;
- disposition minimale (`nav-layout`) : boîtes bloc/inline/texte, conteneurs flex et grid minimaux, flottants gauche/droite avec `clear`, images remplacées, marges et remplissages, effondrement des marges verticales adjacentes, largeur disponible et hauteur selon le contenu, effondrement des espaces et retour à la ligne ;
- display list et rasterisation logicielle headless (`nav-paint`) : rectangles de fond, coins arrondis simples, texte et images, export PPM ; `nav-engine` propage au canvas le fond CSS du document (fond de `html`, ou de `body` lorsque `html` est transparent) ;
- orchestration chargement + parsing + styles + layout + rendu via `nav-engine::Page` et `PageLoader` (URL de base et `<base href>`, feuilles et images récupérées en parallèle, titre, lien sous un point, cible d'un `#fragment`, rendu zoomé) ;
- CLI de diagnostic `nav` qui affiche l'arbre DOM, les styles calculés, l'arbre de disposition, et peut exporter une image PPM ou PNG, depuis un fichier ou une URL ;
- compilateur JavaScript expérimental (`nav-js`) : analyse, inférence de types, interprètes de référence et typé, code natif Cranelift pour les spécialisations numériques, objets, tableaux, fonctions, classes, promesses, `Map`/`Set`, expressions régulières, minuteries et royaumes ;
- liaisons DOM expérimentales (`nav-dom-js`) : le document `nav-dom` vu par les scripts, avec ses interfaces, ses mutations et ses événements, validées contre Chromium ;
- première tranche d'intégration (`nav-browser`) : les scripts classiques d'une page s'exécutent dans l'ordre du document avant la cascade et la disposition, puis leur royaume reste vivant pour les minuteries, les clics et `DOMContentLoaded`/`load` ; en option (`--scripts`) et désactivés par défaut ;
- navigateur fenêtré (`nav-viewer`, `winit` + `softbuffer`) : barre d'adresse éditable (URL, chemin local ou recherche DuckDuckGo), boutons précédent/suivant/recharger, liens cliquables avec URL au survol, historique avec restauration du défilement, ancres, chargement en arrière-plan avec barre de progression et arrêt, pages d'erreur, zoom (adapté par défaut à l'échelle de l'écran), presse-papiers et glisser-déposer de fichiers ;
- tests automatisés ;
- script de vérification locale, Rustfmt et Clippy.

JavaScript reste **expérimental et désactivé par défaut**. Il manque notamment les modules, les générateurs, `Symbol`, `Date`, `fetch`, les formulaires, une grande partie du DOM et l'invalidation incrémentale des styles et de la disposition. L'objet global existe (`globalThis`, `window`, `self`, `this` au niveau supérieur, un `var` comme propriété), mais les API du navigateur qui l'habitent restent très partielles. Les scripts s'exécutent après le parsing complet, sans `document.write` ; `DOMContentLoaded` et `load` sont déclenchés juste après le parsing, sans attendre les sous-ressources. Le royaume reste vivant : les minuteries, les clics et les événements de document peuvent encore changer le DOM, et chaque lot de mutations relance un calcul complet des styles et de la disposition. Ne sont pas encore implémentés : formulaires, cookies, onglets, cache HTTP et rendu GPU. Le CSS, la disposition et le rendu restent volontairement limités (voir les limites ci-dessous). Ces étapes seront ajoutées progressivement, avec des tests et des critères de validation propres.

## Prérequis

- Rust stable, version minimale provisoire : **1.99** ;
- Linux est la première plateforme de développement et de validation.

La toolchain stable est décrite dans [`rust-toolchain.toml`](rust-toolchain.toml).

## Structure

```text
.
├── Cargo.toml                  # workspace
├── LICENSE                     # Mozilla Public License 2.0
├── crates/
│   ├── nav-engine/             # bibliothèque du moteur, sans interface graphique
│   ├── nav-dom/                # arène DOM, NodeId et opérations d'arbre
│   ├── nav-html/               # parsing HTML5 vers nav-dom
│   ├── nav-css/                # sous-ensemble CSS, cascade et styles calculés
│   ├── nav-text/               # mesures et rasterisation de texte partagées
│   ├── nav-layout/             # disposition bloc/inline/texte
│   ├── nav-paint/              # display list + rasterisation logicielle/PPM
│   ├── nav-net/                # URL, fetch file/data/http(s), décodage du texte
│   ├── nav-cli/                # binaire `nav`, point d'entrée de diagnostic/rendu
│   ├── nav-viewer/             # navigateur fenêtré (winit + softbuffer)
│   ├── nav-js/                 # compilateur JavaScript expérimental
│   ├── nav-dom-js/             # DOM vu par les scripts (hôte de nav-js)
│   └── nav-browser/            # scripts avant styles/layout, en option
├── docs/architecture.md        # proposition d'architecture et règles techniques
├── docs/profiling.md           # mesures, benchmarks et outils de profiling
├── docs/licences.md            # synthèse des obligations de licence
├── examples/cafe-orbit/        # page de démonstration dense, sans JavaScript
├── scripts/check.sh            # vérification locale complète
└── VISION.md                   # vision du projet
```

Le détail des responsabilités, des structures de données et des choix techniques se trouve dans [`docs/architecture.md`](docs/architecture.md). La méthode de mesure et les commandes de profiling sont décrites dans [`docs/profiling.md`](docs/profiling.md).

## Commandes

Compiler le workspace :

```sh
cargo build --workspace
```

Lancer la CLI sur un fichier local ou une URL :

```sh
cargo run -p nav-cli -- chemin/vers/page.html
cargo run -p nav-cli --release -- https://example.com/ --out rendu.png
```

Un chemin est lu strictement (UTF-8, ressources locales uniquement) ; une URL
(`http`, `https`, `file`, `data`, `about`) passe par le chargeur réseau.

La CLI affiche la taille de la source, le mode de compatibilité, le nombre
d'erreurs de parsing, le nombre de feuilles de style auteur, l'arbre DOM indenté,
les styles calculés puis l'arbre de disposition. Les erreurs récupérables sont
écrites sur la sortie d'erreur.

Exécuter les scripts classiques de la page avant la cascade et la disposition
(expérimental, désactivé par défaut) :

```sh
cargo run -p nav-cli -- chemin/vers/page.html --scripts --out rendu.png
cargo run -p nav-cli -- chemin/vers/page.html --scripts-reference   # interprète de référence
```

Les scripts `inline` et externes sont exécutés dans l'ordre du document, avec
`console.log` sur la sortie standard. Un script en échec n'arrête pas les
suivants ; son erreur est écrite sur la sortie d'erreur. Les modules sont
signalés comme non pris en charge. Styles et disposition sont ensuite recalculés
entièrement à partir du document muté.

Dans le viewer, la même option s'appelle `--scripts` (ou `NAV_SCRIPTS=1`) :

```sh
cargo run -p nav-viewer -- --scripts chemin/vers/page.html
NAV_SCRIPTS=1 cargo run -p nav-viewer -- chemin/vers/page.html
```

Le royaume y reste vivant : les minuteries avancent avec l'horloge murale, un
clic est distribué au nœud sous le pointeur, et la page est entièrement remise
en forme après chaque changement. Par défaut, un résumé suit le chargement
(`42 script(s), 40 en erreur (--script-log)`) ; `--script-log` (ou
`NAV_SCRIPT_LOG=1`) écrit en plus chaque ligne de console et chaque erreur sur
la sortie d'erreur. `examples/counter.html` sert de démonstration : un
compteur, un message posé par `DOMContentLoaded` et une ligne révélée par
`setTimeout`.

Exporter un rendu headless (PPM P6, ou PNG si le nom finit par `.png`, 800x600) :

```sh
cargo run -p nav-cli -- chemin/vers/page.html --out rendu.ppm
cargo run -p nav-cli -- chemin/vers/page.html --out rendu.png
```

Afficher les durées de chargement, de layout et de rendu :

```sh
cargo run -p nav-cli --release -- chemin/vers/page.html --out rendu.ppm --timings
```

Auditer une page à un viewport précis et capturer un carrousel horizontal :

```sh
cargo run -p nav-cli --release -- examples/shaped.html --width 360 --height 800 \
  --scroll-x .scroll_x=400 --out /tmp/shaped-360.ppm --timings
```

`--scroll-x` accepte un sélecteur simple par nom de balise, `#id` ou `.classe`
et borne l'offset à la plage de défilement du conteneur.

Ouvrir le navigateur (rendu logiciel) :

```sh
cargo run -p nav-viewer --release
cargo run -p nav-viewer --release -- https://example.com/
cargo run -p nav-viewer --release -- chemin/vers/page.html --width 1280 --height 720
```

Sans argument, la page d'accueil s'ouvre avec la barre d'adresse active. Un
argument peut être un fichier, une URL ou un nom de domaine. `--width` et
`--height` fixent la taille initiale en pixels logiques.

| Action | Raccourci |
|---|---|
| Aller à la barre d'adresse | `Ctrl+L`, `F6`, `Alt+D` ou clic |
| Ouvrir l'adresse saisie | `Entrée` (URL, chemin, domaine nu ou recherche) |
| Page précédente / suivante | `Alt+Gauche` / `Alt+Droite`, boutons de la souris, boutons ‹ › |
| Recharger / arrêter | `F5`, `Ctrl+R` ou `R` / `Échap` |
| Zoom | `Ctrl+plus`, `Ctrl+moins`, `Ctrl+0`, `Ctrl+molette` |
| Défiler | molette, flèches, `Espace`, `Page préc./suiv.`, `Début`/`Fin` ; `Maj+molette` à l'horizontale |
| Copier / couper / coller dans la barre | `Ctrl+C` / `Ctrl+X` / `Ctrl+V` |

Le titre de la fenêtre reprend le `<title>` de la page. Les liens s'ouvrent au
clic, leur URL s'affiche en bas à gauche au survol, et un lien `#ancre` fait
défiler la page sans la recharger. Les chargements se font hors du fil de
l'interface ; une erreur réseau ou un type non pris en charge affiche une page
d'erreur, et le rechargement conserve la position de défilement. Un fichier
déposé sur la fenêtre est ouvert.

Compiler un script avec le compilateur JavaScript expérimental (`nav-js`, voir
[`docs/compilation.md`](docs/compilation.md)) :

```sh
cargo run -p nav-js -- dump script.js           # spécialisations inférées
cargo run -p nav-js -- run script.js            # sortie de console.log, puis résultat de la dernière expression
cargo run -p nav-js --release -- bench          # benchmark intégré
cargo run -p nav-js --release -- batch scripts.txt  # scripts séparés par //---, exécutés de trois façons
cargo run -p nav-js --release -- bench --runs 9 script.js
```

Les fonctions dont toutes les valeurs sont des nombres ou des booléens sont
compilées en code machine avec Cranelift ; les autres sont interprétées.
`bench` vérifie d'abord que l'interprète typé et le code natif donnent le même
résultat que l'interprète de référence, puis compare les temps (avec et sans
le temps de compilation) et le nombre d'opérations qui ont dû regarder le type
d'une valeur à l'exécution.

Exécuter les tests :

```sh
cargo test --workspace
```

Les tests du parseur incluent un snapshot vendorisé du corpus `tree-construction`
d'`html5lib-tests` (MIT), sous
`crates/nav-html/tests/data/tree-construction/`. Les cas `#document-fragment`
sont ignorés car l'API de parsing ne couvre que les documents complets. Un autre
snapshot peut être testé sans modifier le dépôt :

```sh
HTML5LIB_TREE_CONSTRUCTION_DIR=/chemin/vers/tree-construction \
  cargo test -p nav-html --test tree_construction tree_construction_external_corpus -- --nocapture
```

Les snapshots golden de disposition et de display list sont déterministes
(backend bitmap). Pour les régénérer après un changement volontaire :

```sh
UPDATE_GOLDEN=1 cargo test -p nav-layout --test golden
UPDATE_GOLDEN=1 cargo test -p nav-paint --test golden
```

Baseline de performance (chargement, parsing, cascade, layout, display list, texte et rendu 800x600) :

```sh
cargo bench -p nav-engine
```

Les commandes détaillées, l'interprétation des phases et les limites de `perf`
sont documentées dans [`docs/profiling.md`](docs/profiling.md).

Vérifier le formatage et les lints :

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
```

Exécuter toutes les vérifications locales (formatage, lints, tests, build release) :

```sh
./scripts/check.sh
```

Construire en mode release :

```sh
cargo build --workspace --release
```

Aucune CI distante n'est configurée. Le script `scripts/check.sh` peut être exécuté à la main et réutilisé plus tard par une forge, un serveur auto-hébergé ou un simple hook local.

## Limites volontaires de cette étape

- Les documents sont chargés par URL : `http`/`https` (HTTP/1.1, pas de HTTP/2, de cookies, de cache ni d'authentification ; limite de 32 Mio par ressource, délai global de 30 s), `file`, `data` et `about:blank`. Les sous-ressources sont les feuilles `<link rel="stylesheet">` et les `<img>` (au plus 300 par page), récupérées en parallèle sur 8 fils au plus, ainsi que la première source `url()` de chaque règle `@font-face`, récupérée séquentiellement ; une ressource en échec est ignorée. Les liens `javascript:`, `mailto:`, etc. ne sont pas suivis. Une page web (non `file:`) ne peut ni charger de ressource `file:` ni ouvrir un lien vers un fichier local ; taper le chemin dans la barre d'adresse reste possible. Les formulaires `method="get"` ou `post` sont envoyés comme une navigation : le viewer permet d'éditer les champs texte/textarea au clic (Entrée soumet, le texte saisi est reflété dans la page avec un curseur), de cocher/décocher les cases et boutons radio, et les contrôles `input`/`select`/`button` sont sérialisés en `application/x-www-form-urlencoded` (également `multipart/form-data` et `text/plain` pour `POST`, avec `formmethod`/`formenctype`/`formaction` sur le bouton). Les entrées d'historique `POST` rejouent leur corps au rechargement et avec précédent/suivant. Le rendu des contrôles reste basique (pas de sélection souris dans le champ, pas de `textarea` multi-ligne, pas d'envoi de fichiers).
- Les documents réseau sont décodés selon le BOM, le `charset` HTTP, `<meta charset>` puis UTF-8 (ou windows-1252 si les octets ne sont pas de l'UTF-8 valide). `Page::load` et la CLI sur un chemin exigent de l'UTF-8 strict.
- Les images sont affichées dans une page générée, le texte brut ligne par ligne ; les autres types (PDF, archives…) produisent une page d'erreur.
- La CLI charge, parse, calcule les styles pour la largeur demandée, construit une disposition (`--width`/`--height`, 800x600 par défaut) puis affiche un résumé, l'arbre DOM, les styles calculés et l'arbre de disposition.
- JavaScript n'est exécuté que sur demande (`--scripts`, `--scripts-reference` pour l'interprète de référence, ou `--scripts`/`NAV_SCRIPTS=1` pour le viewer). Seuls les scripts classiques sont pris en charge : les modules, `document.write`, `defer`/`async` et les coordonnées ou modificateurs des clics ne le sont pas. `DOMContentLoaded` et `load` sont déclenchés juste après le parsing, pas selon les règles de chargement des sous-ressources. Tous les scripts voient le document entièrement parsé. Un script en échec est signalé et les suivants s'exécutent. Le royaume reste vivant : les minuteries avancent avec l'horloge, les clics sont distribués au nœud sous le pointeur, et après chaque lot de mutations les feuilles et images sont récupérées, puis les styles, la disposition et le rendu sont recalculés entièrement : aucune invalidation fine n'existe encore.
- Le rendu est logiciel : export PPM ou PNG (800x600 par défaut) via la CLI et affichage dans une fenêtre via `nav-viewer` (`winit` + `softbuffer`), avec rectangles de fond, texte TrueType (Noto Sans et Noto Sans Mono embarquées ; `font-family` générique mappé sans-serif/serif/monospace, serif retombant sur sans pour l'instant ; les familles nommées chargées via `@font-face` servent à la mesure et à la rasterisation ; une liste `font-family` essaie les familles dans l'ordre et retombe sur la dernière famille générique, ce qui permet d'atteindre une police téléchargée même lorsqu'une police locale la précède), métriques partagées entre disposition et peinture, et images JPEG/PNG/GIF/WebP/ICO. Chaque règle `@font-face` charge la première source `url()` récupérable (les descripteurs non pris en charge comme `font-display` ou `font-stretch` sont ignorés sans invalider la règle) et mappe simplement weight/style sur quatre faces. Les images réduites sont lissées par moyennage de la zone source. Le zoom du viewer agrandit la display list (géométrie, rayons, tailles de police) : le texte est re-rasterisé à la taille finale plutôt qu'étiré ; il vaut par défaut le facteur d'échelle de l'écran. Pas de GPU. Le rendu de texte ne fait pas encore de shaping ni de bidi. Un exemple minimal est fourni dans `docs/examples/webfont.html` ; chargez-le par URL (`nav file:///…/webfont.html`) plutôt que par chemin pour que les sous-ressources réseau soient récupérées.
- Le CSS pris en charge se limite aux sélecteurs de type, universel, id, classe, attribut (`[attr]`, `[attr=value]`), descendant et aux combinateurs enfant, adjacent et général (`>`, `+`, `~`), aux pseudo-classes `:root`, `:empty`, `:first-child`, `:last-child`, `:only-child`, `:first-of-type`, `:last-of-type`, `:nth-child(...)`, `:nth-last-child(...)`, `:nth-of-type(...)`, `:nth-last-of-type(...)`, `:not(...)`, `:is(...)`, `:where(...)` et `:has(...)`, et aux pseudo-éléments `::before`/`::after` (`:before`/`:after`) ; aux propriétés `display` (`block`, `inline`, `inline-block`, `flex`, `grid`, `contents`, `none`), `position` (`static`, `relative`, `absolute`, `fixed`) avec `top`/`right`/`bottom`/`left`, `float` (`left`, `right`, `none`) et `clear` (`left`, `right`, `both`, `none`), `color`, `background-color`, `background-image` limité à `linear-gradient()` (direction `to ...` ou angle, arrêts en pourcentage) et le raccourci `background` pour une couleur unie ou un dégradé linéaire, `border-radius` avec rayons en pixels ou pourcentages, `min-height`/`max-height` en pixels ou `vh`, `font-size`, `font-weight`, `font-style`, `line-height`, `width`, `height`, `min-width`, `max-width`, `margin`, `padding`, `border` et ses variantes par côté (`border-top`/`right`/`bottom`/`left`, `border-*-width`/`style`/`color`, raccourcis `border-width`/`style`/`color`), `overflow`/`overflow-x`/`overflow-y` (avec découpe par axe ; défilement horizontal par conteneur dans le viewer au geste horizontal ou avec Maj + molette) et `scroll-snap-type: x mandatory | proximity` avec `scroll-snap-align: start | center | end` sur les enfants directs (MVP horizontal), `text-align`, `letter-spacing`, `text-transform` (`none`, `uppercase`, `lowercase`, `capitalize`), `text-decoration` (`underline`, `overline`, `line-through`), `outline` et `outline-offset`, `box-sizing`, `white-space`, `vertical-align`, `content` (chaînes, `attr()`, `counter()`, `counters()`, `url()`, `none`, `normal`), `counter-reset` et `counter-increment` et aux propriétés de conteneur flex `flex-direction` (`row`, `row-reverse`, `column`, `column-reverse`), `flex-wrap` (`nowrap`, `wrap`, `wrap-reverse`), `justify-content`, `align-items`, `align-self`, `flex-grow`, `flex-shrink`, `flex-basis`, le raccourci `flex`, `gap`/`row-gap`/`column-gap` et `order`, ainsi qu'aux propriétés de grille `grid-template-columns`, `grid-template-rows`, `grid-column`, `grid-row`, `grid-template-areas`, `grid-area`, `grid-auto-flow`, `justify-items` et `justify-self` ; aux propriétés personnalisées `--x` avec `var(--x, fallback)` ; aux longueurs en pixels et aux expressions `calc()` avec `+`, `-`, `*`, `/` et parenthèses, ainsi qu'à `min()`, `max()` et `clamp()`, en pixels, pourcentages ou `rem` selon la propriété ; à `font-size` en `px`, `em`, `rem` ou `%` et `line-height` en `normal`, facteur sans unité, `px`, `em`, `rem` ou `%` ; aux pourcentages pour `width`, `min-width` et `max-width` ; aux marges automatiques horizontales (`margin: auto`) pour centrer une boîte de largeur définie, y compris dans une ligne flex (`margin-left: auto` pousse un item à droite) ; et aux couleurs nommées, hexadécimales, `rgb()`/`rgba()` et `transparent`. L'attribut HTML `hidden` masque l'élément via la feuille de style par défaut ; `overflow: hidden` et les propriétés par axe découpent le contenu débordant ; les valeurs `auto`/`scroll` découpent aussi, mais le viewer permet le défilement horizontal par conteneur au geste horizontal ou avec Maj + molette ; des barres de défilement superposées indiquent la position verticale de la page et horizontale de chaque conteneur, sans modifier la disposition ; le pouce peut être glissé et un clic sur la piste avance d'une page.
- Le support grid est volontairement minimal : `display: grid`, `grid-template-columns` et `grid-template-rows` avec des pistes en pixels, pourcentages, `fr`, `auto` ou expressions `calc()`/`min()`/`max()`/`clamp()`, `repeat(n, …)`, `repeat(auto-fill/auto-fit, …)`, `minmax(min, max)` avec minimum réservé, `grid-column`/`grid-row` avec `span N`, numéros de ligne explicites (négatifs compris, `1 / -1` couvrant toute la grille) ou paires `début / fin`, le raccourci `grid-area` (`ligne-début / colonne-début / ligne-fin / colonne-fin` ou nom de zone), `grid-template-areas` avec `grid-area: <nom>` pour placer un élément dans une zone rectangulaire, `justify-items`/`justify-self` pour l'alignement horizontal dans la cellule, `justify-content` pour répartir l'espace libre entre les colonnes fixes, `grid-auto-flow` (`row`, `row dense`, `dense`) pour le remplissage ligne par ligne ou avec comblement des trous, et `gap`/`row-gap`/`column-gap`. Les items sont placés automatiquement ligne par ligne, les pistes `fr` et `auto` se partagent l'espace libre restant, les lignes automatiques prennent la hauteur de leur contenu, et les items à hauteur automatique sont étirés à la hauteur de leur cellule. Les noms de lignes, `grid-auto-flow: column` et les zones non rectangulaires ne sont pas pris en charge ; `auto-fit` ne replie pas les pistes vides et le nombre de répétitions ignore les pistes voisines.
- Le support flexbox est volontairement partiel : main axis horizontal ou vertical (`row`/`row-reverse`/`column`/`column-reverse`) avec `flex-wrap` (`nowrap`, `wrap`, `wrap-reverse`), `flex-grow`, `flex-shrink`, `flex-basis`, le raccourci `flex`, `gap` (`row-gap`/`column-gap`), `align-self` et `order`, sans `align-content` ni alignement sur la ligne de base. Les items partent de leur `flex-basis` quand il est défini, sinon de leur taille intrinsèque ou explicite ; `order` les réordonne, l'espace libre est réparti selon `flex-grow`, les items qui débordent sont réduits selon `flex-shrink` (sans tenir compte des tailles min-content), les gaps espacent les items et les lignes, `align-self` surcharge `align-items` par item, `justify-content` répartit l'espace libre restant de chaque ligne, les marges automatiques absorbent l'espace libre avant `justify-content`, les lignes sont étirées transversalement comme avec `align-content: stretch`, et `align-items: stretch` étire la dimension transversale automatique. La page `examples/flex.html` sert de smoke test visuel.
- Le positionnement est basique : les boîtes `absolute` et `fixed` sortent du flux et n'influencent pas la taille de leur parent. Une boîte absolue se résout contre la boîte de remplissage (padding box) de l'ancêtre positionné le plus proche, ou contre le viewport à défaut, et une boîte fixe contre le viewport ; `top`/`left` priment sur `bottom`/`right`, une boîte sans décalage conserve sa position statique, les décalages de `position: relative` sont appliqués après la disposition sans affecter le flux, et une largeur automatique sans encarts opposés utilise une approximation shrink-to-fit fondée sur la largeur max-content.
- Les feuilles de style auteur sont lues dans les éléments `<style>`, les attributs `style` et les `<link rel="stylesheet">` (URL résolues contre l'URL de base du document). `@import` n'est pas pris en charge. Les blocs `@media` se limitent aux types `screen`/`all`, aux conditions `min-width`/`max-width` en pixels et à `prefers-color-scheme: dark | light` ; la cascade les réévalue à la largeur réelle du viewport (la CLI charge au `--width` demandé, le viewer restyle au redimensionnement/zoom) et au schéma de couleurs choisi (`--dark` dans la CLI, touche `T` dans le viewer pour basculer, sans rechargement).
- Les pseudo-éléments `::before`/`::after` (et la forme historique `:before`/`:after`) sont pris en charge : `content` combine chaînes littérales, `attr()`, `counter()`/`counters()` (avec `counter-reset`/`counter-increment`, styles décimal, alpha et romain) et `url()` pour une image générée ; `none`/`normal` ou une valeur absente ne produisent pas de boîte. Les compteurs sont résolus dans l'ordre du document, `::before` avant les enfants et `::after` après eux ; les autres pseudo-éléments ne génèrent pas de boîte.
- Les images `<img>` (JPEG, PNG, GIF, WebP, ICO et SVG statique ; locales, distantes ou `data:`) sont décodées et dimensionnées par leurs métriques intrinsèques ou `width`/`height` CSS ; sans `src`, le premier candidat de `srcset` est utilisé. Les images de fond via `url()` ne sont pas prises en charge. Seul `linear-gradient()` est accepté comme `background-image` : pas de dégradés radiaux, répétés ni de couches multiples.
- Les dépendances externes de production sont `html5ever` (MIT OR Apache-2.0), `cssparser` (MPL-2.0), `image` (MIT OR Apache-2.0), `fontdue` (MIT OR Apache-2.0 OR Zlib), `url` (MIT OR Apache-2.0), `encoding_rs` ((Apache-2.0 OR MIT) AND BSD-3-Clause), `ureq` (MIT OR Apache-2.0), `rustls` (Apache-2.0 OR ISC OR MIT) avec `ring` (Apache-2.0 AND ISC) et `webpki-roots` (CDLA-Permissive-2.0), `winit` (Apache-2.0), `softbuffer` (MIT OR Apache-2.0) et `arboard` (MIT OR Apache-2.0). Le compilateur JavaScript expérimental ajoute les crates `cranelift-*` (Apache-2.0 WITH LLVM-exception). Le détail est dans [`docs/licences.md`](docs/licences.md). Les polices Noto Sans et Noto Sans Mono embarquées sont distribuées sous licence SIL Open Font License 1.1 (voir `crates/nav-text/assets/LICENSE-Noto.txt`).
- Les contenus de `<template>` sont stockés comme enfants ordinaires du template.
- Les espaces de noms des éléments et des attributs (`xlink`, `xml`, `xmlns`) sont conservés.
- Les cas `#document-fragment` du corpus `html5lib-tests` ne sont pas exécutés ; seul le parsing de documents complets est exposé.

Ces limites sont explicites afin d'éviter d'introduire des fonctionnalités fictives ou des abstractions prématurées.

## Licence

Le code original de Nav est distribué sous **Mozilla Public License 2.0** (MPL-2.0). Le texte complet se trouve dans [`LICENSE`](LICENSE).

Les implications de cette licence et des dépendances futures sont résumées dans [`docs/licences.md`](docs/licences.md). Ce document est une synthèse technique, pas un avis juridique.
