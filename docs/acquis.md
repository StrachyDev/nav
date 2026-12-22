# Acquis (déjà réalisé)

Ce document regroupe l’état fonctionnel et les chantiers terminés, extraits de `prochaines-etapes.md` pour garder la reprise focalisée sur ce qui reste.

## État actuel (branche `navigable`)

Derniers commits : voir `git log --oneline -10` (l’historique évolue vite).

Fonctionnel :
- Chargement HTML local UTF-8 (`nav-engine` / `Page::load`).
- DOM en arène (`nav-dom`).
- Parsing HTML5 via `html5ever` (`nav-html`), validé sur le corpus `tree-construction` d’`html5lib-tests` (3165 cas, 192 fragments ignorés, 0 échec).
- CSS minimal (`nav-css`) : sélecteurs type/universel/id/classe/attribut/descendant et combinateurs `>`/`+`/`~`, pseudo-classes `:root`, `:empty`, `:first-child`, `:last-child`, `:only-child`, `:first-of-type`, `:last-of-type`, `:nth-child(...)`, `:nth-last-child(...)`, `:nth-of-type(...)`, `:nth-last-of-type(...)`, `:not(...)`, `:is(...)`, `:where(...)` et `:has(...)`, blocs `@media` `screen`/`all` avec `min-width`/`max-width` en pixels et `prefers-color-scheme: dark | light`, cascade, `!important`, `style` inline, UA stylesheet (dont `[hidden]`), `display/position/top/right/bottom/left/float/clear/color/background-color/background-image (linear-gradient)/background (couleur unie ou dégradé linéaire)/border-radius (px et %)/min-height/max-height (px et vh)/font-size/font-weight/font-style/line-height/width/height/min-width/max-width/margin/padding/border/overflow/overflow-x/overflow-y/letter-spacing/text-transform/text-decoration/outline/outline-offset/text-align/box-sizing/white-space/vertical-align/flex-direction/flex-wrap/flex-grow/flex-shrink/flex-basis/flex/justify-content/align-items/align-self/justify-items/justify-self/grid-auto-flow/order`, `font-size` en `px/em/rem/%`, `line-height` en `normal`/facteur/`px/em/rem/%`, `letter-spacing` en `px/em/rem`, `min-width`/`max-width` en `px/%` ou `none`, `calc()`/`min()`/`max()`/`clamp()` (`+`, `-`, `*`, `/`, parenthèses) en `px`/pourcentages/`rem`, propriétés personnalisées `--x` et `var()`, couleurs `rgb()`/`rgba()` ; chargement des `<link rel="stylesheet">` locaux par `nav-engine`.
- Layout minimal (`nav-layout`) : bloc/inline/texte/inline-block, blocs anonymes, conteneurs flex (`row`/`row-reverse`/`column`/`column-reverse`, `flex-wrap`), conteneurs grid (pistes `px`/`%`/`fr`/`auto`, `repeat`, `minmax`, spans, gaps), positionnement absolu/fixe/relatif de base, marges/padding/bordures, effondrement des marges verticales (frères, blocs vides et premier/dernier enfant), `width` px/`%`/auto, `height` px/auto, contraintes `min-width`/`max-width`, marges automatiques horizontales (y compris `margin-left: auto` dans une ligne flex), largeur max-content des conteneurs flex tenant compte de leurs propres gaps, effondrement des espaces, wrapping texte et `<br>`, métriques de ligne issues de `line-height`, blocs insérés dans un contexte inline replacés sur leur propre ligne.
- Texte (`nav-text`) : `TextEngine` TrueType (`fontdue`, quatre faces Noto Sans embarquées : regular, bold, italic, bold-italic) et bitmap 5x7 de repli, avances/métriques/masques partagés par layout et paint, sélection de face par `font-weight` et `font-style`.
- Rendu headless (`nav-paint`) : display list, fonds, texte (TrueType embarquée via `nav-text`, fallback bitmap 5x7), images JPEG/PNG/GIF/WebP/ICO lissées par moyennage de la zone source, contours arrondis, ascenseurs superposés pour la page et les conteneurs scrollables, export PPM ; couleur d'effacement du canvas issue du fond de `html` ou, si transparent, de `body`.
- CLI (`nav-cli`) : dump DOM/styles/layout + `--out rendu.ppm`, rendu à partir du layout déjà calculé ; `--width`/`--height` choisissent le viewport et `--scroll-x balise|#id|.classe=pixels` capture une zone horizontale.
- Réseau (`nav-net`) : `Fetcher` pour `http`/`https` (`ureq` + `rustls`/`ring`), `file` (index des dossiers), `data` et `about:blank` ; décodage des encodages (`encoding_rs`) ; interprétation de la barre d'adresse. `PageLoader` (`nav-engine`) charge une page et ses feuilles/images par URL, en parallèle.
- Navigateur (`nav-viewer`) : barre d'adresse, précédent/suivant/recharger/arrêter, liens cliquables, formulaires `GET` et `POST` (champs texte/textarea éditables, cases à cocher/boutons radio cliquables avec état affiché dans la page, sérialisation des contrôles, corps de `POST` rejoué par l'historique), ancres, historique avec défilement restauré, chargement en arrière-plan, pages d'accueil et d'erreur, zoom, presse-papiers.
- Viewer (`nav-viewer`, `winit` + `softbuffer`) : affichage logiciel + scroll vertical et horizontal par conteneur, layout conservé entre les frames et reconstruit seulement au redimensionnement ; barres de défilement superposées, pouce déplaçable et clic sur la piste ; snap horizontal `mandatory`/`proximity` sur enfants directs ; titre avec le nom du fichier, taille de fenêtre initiale via `--width`/`--height`, rechargement `R`/`F5` avec conservation de la dernière frame en cas d'erreur.
- Page de démo : `examples/demo.html` ; smoke test flexbox : `examples/flex.html`.
- JavaScript expérimental (`nav-js`, `nav-dom-js`, `nav-browser`) : scripts classiques d’une page exécutés dans l’ordre du document avant styles/layout, sur option (`--scripts`, `--scripts-reference`), désactivés par défaut. Modules, `document.write`, `defer`/`async`, `DOMContentLoaded`/`load`, minuteries après chargement et invalidation fine restent absents.

Validation habituelle : `./scripts/check.sh` (fmt, clippy `-D warnings`, tests, build release). La non-régression de layout/paint est verrouillée par des golden tests déterministes, et `cargo bench -p nav-engine` fournit une baseline de performance.

## Chantiers terminés

### 1. Valider le parseur HTML avec un corpus tree-construction — terminé

Le snapshot du corpus `tree-construction` d’`html5lib-tests` (commit `9329e64`,
57 fichiers `.dat` de premier niveau) est vendorisé dans
`crates/nav-html/tests/data/tree-construction/` avec sa licence MIT. Résultat
actuel : **3165 cas passent, 192 cas `#document-fragment` sont ignorés, 0 échec**.
Le sous-dossier upstream `scripted/` est exclu : il attend les mutations DOM
produites par des scripts inline, que Nav n’exécute pas.

Le harness est `crates/nav-html/tests/tree_construction.rs`. Il compare les
arbres produits par l’adaptateur au format texte du corpus et vérifie les deux
modes de scripting. Les cas `#script-on` sont exécutés avec le drapeau activé,
les cas `#script-off` avec le drapeau désactivé, et les cas sans marqueur dans
les deux modes. Un snapshot externe peut être testé sans modifier le dépôt :

```sh
HTML5LIB_TREE_CONSTRUCTION_DIR=/chemin/vers/tree-construction \
  cargo test -p nav-html --test tree_construction tree_construction_external_corpus -- --nocapture
```

Écarts corrigés pendant la validation :
- option `ParseOptions::scripting_enabled` (Nav n’exécute les scripts que sur option) ;
- espaces de noms des attributs (`xlink`, `xml`, `xmlns`) conservés dans le DOM ;
- points d’intégration MathML/`annotation-xml` signalés à `html5ever` ;
- contenu de `<selectedcontent>` rempli même quand l’`<option>` est fermée
  implicitement ;
- parsing `.dat` : lignes de données commençant par `#`, lignes vides finales
  des arbres attendus, séparateurs de tests.

Critère de sortie respecté : le corpus s’exécute via `cargo test --workspace` et
`./scripts/check.sh`. Reste non couvert par construction : l’API
`#document-fragment` (seul le parsing de documents complets est exposé).

### 2. Rendre le texte/layout inline plus robuste — terminé (MVP)

Objectif : réduire les débordements visuels restants et rendre le flux texte plus prévisible.

Fait :
- effondrement des espaces blancs (suites d'espaces, tabulations, retours ligne)
  en un seul espace ;
- suppression des espaces en début et fin de ligne, y compris entre boîtes
  inline adjacentes ;
- contexte de mise en ligne partagé par les boîtes inline imbriquées, avec
  marges/remplissages horizontaux et césure caractère par caractère des mots
  trop longs ;
- retours à la ligne explicites via `<br>` (y compris `<br><br>` pour une ligne
  vide) ;
- blocs rencontrés dans un contexte inline : nouvelle ligne et largeur du bloc
  conteneur, sans décalage horizontal ni chevauchement ;
- prise en charge de l'attribut HTML `hidden` via `[hidden]` dans la feuille UA,
  et des sélecteurs d'attribut `[attr]` / `[attr=value]` ;
- clipping implicite au viewport dans le rasteriseur ;
- tests de layout dédiés.

Vérification de stress : `examples/youtube.html` (fichier local non versionné)
ne produit plus de boîte dépassant la largeur du viewport après le correctif
bloc-dans-inline ; les éléments `hidden` sont absents de l'arbre de layout.

Reste hors périmètre pour l'instant : fonds inline répétés sur chaque ligne,
valeurs `white-space` autres que `normal`/`nowrap`.

### 3. Étendre CSS/layout — acquis
Fait :
- tableaux (`display: table`, `table-row`, `table-row-group`, `table-cell`) : placement en colonnes (largeurs préférées distribuées proportionnellement à la largeur du tableau), `colspan`/`rowspan`, hauteur de ligne = cellule la plus haute avec étirement des cellules, groupes de lignes, légendes et cellules errantes en pleine largeur ; pas de `border-collapse`/`border-spacing` ni de `vertical-align` dans les cellules ;
- flottants `float: left | right | none` et `clear: left | right | both | none` : placement des boîtes, réduction de l’espace des lignes inline qui les longent et avancée sous les flottants ciblés ; MVP sans formes ni interaction complexe entre plusieurs flottants ;
- pseudo-classes `:is(...)` et `:where(...)` : listes de sélecteurs complets,
  liste permissive (une entrée invalide est ignorée sans casser la règle),
  spécificité de `:is()` égale à son argument le plus spécifique et spécificité
  nulle pour `:where()` ;
- pseudo-classe `:has(...)` : sélecteurs relatifs avec combinateurs descendant,
  enfant, frère adjacent et frère suivant, spécificité de l'argument le plus
  spécifique ;
- grid minimal : conteneurs `display: grid`, `grid-template-columns` et
  `grid-template-rows` avec des pistes en `px`, pourcentages, `fr`, `auto` ou
  expressions `calc()`/`min()`/`max()`/`clamp()`, `repeat(n, …)`,
  `repeat(auto-fill/auto-fit, …)` (compte calculé sur la
  dimension du conteneur), `minmax(min, max)` avec minimum réservé,
  `grid-column`/`grid-row` avec `span N`, numéros de ligne explicites (y
  compris négatifs comme `1 / -1`) et paires `début / fin`, le raccourci
  `grid-area`, `grid-template-areas` avec placement par nom de zone, `gap`,
  placement automatique ligne par ligne (`grid-auto-flow: row`, `dense`), lignes `fr` réparties dans une hauteur définie,
  lignes automatiques dimensionnées par leur contenu et étirement vertical des
  items à hauteur automatique ;
- flexbox : conteneurs `display: flex`,
  `flex-direction: row | row-reverse | column | column-reverse`,
  `flex-wrap: nowrap | wrap | wrap-reverse`, `justify-content` (`flex-start`,
  `flex-end`, `center`, `space-between`, `space-around`, `space-evenly`),
  `align-items` (`flex-start`, `flex-end`, `center`, `stretch`),
  `align-self` (`auto` et les mêmes valeurs), `flex-grow`, `flex-shrink`,
  `flex-basis`, le raccourci `flex`, `gap`/`row-gap`/`column-gap` et `order` ;
  les items utilisent leur `flex-basis` défini, sinon leur taille explicite ou
  max-content, `order` les réordonne, l'espace libre est réparti
  selon `flex-grow`, le débordement est réduit selon `flex-shrink`, les gaps
  espacent les items et les lignes, `align-self` surcharge l'alignement
  transversal, `stretch` étire la dimension transversale automatique, les lignes
  sont étirées transversalement comme avec `align-content: stretch`, les marges
  automatiques sont ramenées à zéro et les nœuds texte blancs isolés sont
  ignorés ;
- positionnement basique : `position: absolute | fixed` sort du flux et ne
  contribue plus à la taille du parent, avec `top`/`right`/`bottom`/`left` ;
  les boîtes absolues se résolvent contre la boîte de remplissage de l'ancêtre
  positionné le plus proche (ou le viewport à défaut), les boîtes fixes contre
  le viewport ; `static` et `relative` restent dans le flux, et les décalages de
  `relative` sont appliqués après la disposition ; `sticky` reste aussi dans le
  flux et garde la boîte visible selon `top`/`bottom` pendant le défilement,
  sans dépasser son bloc conteneur (axe vertical seulement) ;
- blocs `@media` : types `screen`/`all` (et `print` ignoré), conditions
  `min-width`/`max-width` en pixels et `prefers-color-scheme: dark | light`,
  listes de requêtes et imbrication ; évalués par
  `StyleTree::compute_with_viewport`/`compute_with_media`, avec 800 px et le
  schéma clair par défaut ;
- combinateurs `>` (enfant), `+` (frère adjacent) et `~` (frère général),
  avec prise en compte des seuls éléments parmi les frères ;
- `display: inline-block` : conteneur bloc au niveau inline, largeur explicite
  ou shrink-to-fit approximée par la largeur max-content du contenu et bornée
  à l'espace disponible ;
- `margin: auto` horizontal : répartition de l'espace libre entre marges
  automatiques, centrage d'une boîte de largeur définie ou limitée par
  `max-width`, marges verticales automatiques ramenées à zéro ;
- `min-width`/`max-width` en px ou pourcentage, `max-width: none`, avec
  priorité à `min-width`, application à `box-sizing` et aux images remplacées
  (ratio intrinsèque conservé quand la hauteur reste automatique) ;
- `font-size` relatif (`em`, `rem`, `%`) résolu contre la taille du parent,
  la racine ou la valeur initiale selon le cas, avec héritage correct ;
- `line-height` (`normal`, facteur sans unité, `px`/`em`/`rem`/`%`) : métriques
  de ligne utilisées par le layout, `normal` résolu depuis les métriques de la
  police réellement mesurée, héritage d'un facteur tel quel et d'une longueur
  comme valeur absolue ;
- `calc()`, `min()`, `max()` et `clamp()` : additions, soustractions,
  multiplications et divisions avec parenthèses ; `min()`/`max()` acceptent
  jusqu'à quatre arguments et `clamp()` exactement trois ; les pourcentages
  sont résolus contre la largeur du bloc conteneur pour
  `width`/`min-width`/`max-width`, les `rem` contre la taille de police racine
  et les résultats purement en pixels restent des longueurs absolues ; utilisé
  par `width`, `height`, `min-width`, `max-width`, `max-height`,
  `top`/`right`/`bottom`/`left`, `flex-basis`, `margin`, `padding` et `gap` ;
- couleurs `rgb()`/`rgba()` (syntaxe virgule et moderne, canaux numériques ou
  en pourcentage, alpha) ;
- pourcentages pour `width`, résolus contre la largeur du bloc conteneur puis
  bornés à l'espace disponible ;
- bordures `solid`/`dashed`/`dotted` par côté (`border`, `border-top`/`right`/`bottom`/`left`,
  `border-*-width`/`style`/`color` et raccourcis `border-width`/`style`/`color`),
  prises en compte dans les boîtes de layout et peintes par `nav-paint` avec
  leur couleur propre ;
- `overflow: hidden` et `overflow-x`/`overflow-y` : clip des descendants et du contenu à la padding box sur les axes concernés, appliqué dans la display list puis au raster ; `auto` et `scroll` découpent également et exposent un conteneur de défilement au viewer, tandis que `hidden` découpe sans capter la molette ; `display: contents` promeut les enfants dans le contexte du parent ;
- `text-align: left/center/right` : alignement des lignes inline dans un bloc,
  hérité et appliqué au layout ;
- `font-weight` et `font-style` (`normal`, `italic`, `oblique`) : hérités,
  mappés sur les faces regular/bold/oblique/bold-oblique pour la mesure et la
  peinture ;
- `letter-spacing` (`normal`, `px`/`em`/`rem`), `text-transform`
  (`none`/`uppercase`/`lowercase`/`capitalize`) et `text-decoration`
  (`underline`/`overline`/`line-through`) : espacement intégré à la mesure et à
  la rasterisation du texte, casse transformée avant mesure, décorations
  propagées aux descendants et peintes avec la couleur du texte ;
- `outline` (`largeur`, `solid`, couleur) et `outline-offset` : contour peint
  autour du border box, sans effet sur la disposition ;
- `box-sizing: content-box | border-box` : `width` désigne la content box ou la
  border box, les largeurs restant bornées à l'espace disponible ;
- feuilles `<link rel="stylesheet">` locales : sources collectées dans l'ordre
  du document et chemins résolus relativement au fichier HTML ;
- `white-space: normal | nowrap` : `nowrap` empêche le retour à la ligne du
  texte, hérité comme en CSS ;
- propriétés personnalisées `--x` et `var(--x, fallback)` : héritage,
  substitution paresseuse et repli, sans `@property` ; stockage en deltas
  chaînés (valeurs locales + parent partagé) pour éviter de recopier toute la
  table à chaque élément ;
- `vertical-align` inline : `baseline`, `middle`, `top`, `bottom`, `sub`,
  `super` et longueurs px ;
- images locales : décodage JPEG/PNG/GIF/WebP dans `nav-engine`, boîtes
  remplacées dimensionnées par les attributs intrinsèques ou `width`/`height`
  CSS, peinture mise à l'échelle ;
- pseudo-classes `:root`, `:empty`, `:first-child`, `:last-child`,
  `:only-child`, `:first-of-type`, `:last-of-type`, `:nth-child(...)`,
  `:nth-last-child(...)`, `:nth-of-type(...)`, `:nth-last-of-type(...)`,
  `:not(...)`, `:is(...)`, `:where(...)`, `:has(...)`, `:checked`,
  `:disabled`, `:enabled`, `:hover`, `:focus` et `:active` ; les autres
  pseudo-classes d'état restent non matchées ;
- index des règles par clé de sélecteur droit (id/classe/type/universel) :
  `examples/youtube.html` avec ses 16 feuilles (≈4 Mo de CSS) passe d’environ
  28 s à moins d’une seconde de calcul de styles, à rendu identique.

### 4. Viewer / UX de debug — terminé

Objectif : rendre les itérations visuelles plus rapides.

Fait :
- le titre de la fenêtre affiche le nom du fichier ;
- la taille de fenêtre initiale est configurable avec `--width`/`--height` ;
- `R` ou `F5` recharge le fichier depuis le disque, vide le cache de layout et
  reconstruit les styles au prochain rendu ; le scroll vertical revient en haut
  et les offsets horizontaux par conteneur sont réinitialisés ;
- un rechargement en échec journalise l'erreur et conserve la dernière frame
  affichée ; les offsets de scroll ne sont modifiés qu'après un rechargement
  réussi car les `NodeId` appartiennent à l'ancien document.

### 5. Texte réel (avant GPU) — terminé (spike intégré)

Objectif : remplacer la police bitmap 5x7 par une mesure/rendu de police réaliste.

Fait :
- crate `nav-text` : `TextEngine`, `TextStyle`, `LineMetrics`, `GlyphBitmap` ;
- backend TrueType via `fontdue` avec quatre faces Noto Sans embarquées dans
  `crates/nav-text/assets/` (regular, bold, italic, bold-italic) ;
- backend bitmap 5x7 conservé pour des tests déterministes et comme repli ;
- avances proportionnelles, crénage quand la police le fournit, métriques
  verticales et masques de couverture ;
- moteur partagé par `nav-layout` et `nav-paint` : la display list transporte le
  moteur utilisé par la disposition, donc mesure et peinture ne divergent pas ;
- `Page` utilise la police TrueType ; les constructeurs `LayoutTree::build*`
  historiques gardent le backend bitmap pour ne pas casser les tests de layout ;
- repositionnement des glyphes sur la ligne de base avec demi-interligne dérivé
  de `line-height`.

- `font-weight` et `font-style` réels : la cascade sélectionne la face adaptée
  (`regular`, `bold`, `italic`, `bold-italic`), utilisée à l'identique par la
  mesure, le retour à la ligne et la rasterisation ;

Reste à faire pour un texte complet :
- shaping, bidi, ligatures et scripts complexes ;
- cache de glyphes rasterisés au lieu de re-rasteriser à chaque frame ;
- runs de glyphes pré-positionnés dans la display list si le shaping l'exige.

Critère de sortie respecté : rendu texte lisible avec police TrueType, métriques
cohérentes entre layout et paint.

### 6. Mesure et non-régression — terminé

Objectif : pouvoir mesurer avant d'optimiser et détecter les régressions de
sortie.

Fait :
- benchmarks `divan` dans `crates/nav-engine/benches/engine.rs` : parsing HTML,
  cascade, `Page::load`, largeur de texte, rasterisation d'un mot, layout bitmap
  et TrueType, display list, rendu 800x600 et pipeline complet `Page::render` ;
- mode `nav-cli --timings` : durées du chargement, du layout et du rendu ;
  la CLI et le viewer peignent le layout déjà calculé au lieu d'en refaire un
  second ;
- diagnostic mémoire d'une page extrême (`examples/chatprime.html`) :
  `Page::load` et surtout `StyleTree::compute` sont le pic ; les propriétés
  personnalisées sont stockées en deltas chaînés et une surcharge crée une
  petite couche au lieu de recopier la table héritée, ce qui maintient le pic
  autour de ~89 Mo ; avec `:is()`/`:where()` désormais évalués, la page rend son
  vrai thème sombre et le chargement (~3,9 s) est dominé par la cascade ;
- méthode, commandes `perf`/flamegraph et lecture des résultats documentées
  dans `docs/profiling.md` ;
- golden tests de l'arbre de disposition (`crates/nav-layout/tests/golden/`) et
  de la display list (`crates/nav-paint/tests/golden/`), générés avec le
  backend bitmap pour être déterministes ;
- régénération explicite des snapshots via `UPDATE_GOLDEN=1`, avec revue du
  diff avant commit.
- audit multi-viewport de `examples/shaped.html` : dimensions desktop/mobile
  reproductibles dans le CLI, fond canvas synchronisé avec le viewport de
  layout, offset horizontal ciblé pour capturer le carrousel (`--scroll-x
  .scroll_x=400`). Les slides à 100 % de largeur débordent par conception et
  sont défilables ; ne pas les rétrécir pour supprimer leur débordement.
- propriétés CSS repérées dans la feuille shaped sans effet complet :
  `font-family` et `user-select`. `scroll-snap-type`, `scroll-snap-align`,
  `outline`, `text-decoration`, `letter-spacing`, `text-transform`,
  `font-weight` et `font-style` sont désormais pris en charge. La feuille ne
  contient pas de `@media`.
- `scroll-snap-type: x mandatory | proximity` et `scroll-snap-align: start |
  center | end` : points d'accroche horizontaux sur enfants directs dans les
  zones scrollables ; le viewer réutilise le layout courant pour le hit-test et
  avance au prochain point dans le sens du geste pour `mandatory`; la CLI
  applique le point le plus proche à `--scroll-x` ; la proximité est un seuil
  fixe de 24 px dans ce MVP.

Baseline indicative sur la machine de développement (release, démo `demo.html`) :
parsing ~45 µs, cascade ~16 µs, layout TrueType ~25 µs, display list ~0,5 µs,
rendu 800x600 ~1,9 ms, `Page::load` ~0,10 ms après initialisation du cache de
police (environ 80 ms pour la première page d'un processus). Le rendu logiciel
domine le reste du chemin d'affichage.

Conséquence : les optimisations candidates (cache/atlas de glyphes,
rasterisation par spans, repaint partiel, cache de layout, runs de glyphes)
sont documentées dans le backlog de `docs/architecture.md` et ne seront
intégrées qu'après un déclencheur mesuré. Le cache de glyphes seul ne
représenterait qu'environ 5 % de la frame actuelle.

### 7. Navigation — terminé (MVP)

Objectif : passer d'un afficheur de fichiers à un navigateur pour pages
statiques.

Fait :
- crate `nav-net` : URL WHATWG (`url`), `Fetcher` en ligne ou hors ligne,
  `file:` avec index HTML des dossiers, `data:` (base64 tolérant),
  `about:blank`, HTTP/1.1 via `ureq` (redirections, gzip, délais, 32 Mio max)
  et TLS `rustls` + `ring` + `webpki-roots` (compile avec MSVC seul, sans
  CMake/NASM) ; décodage BOM / `charset` HTTP / `<meta charset>` / UTF-8 puis
  windows-1252 ; `parse_address` (URL, chemins Windows/Unix, domaines nus,
  `localhost`, recherche DuckDuckGo HTML) ;
- `nav-engine` : `Source` porte une URL, `Page::from_source`, `PageLoader`
  (documents HTML, images et texte enveloppés, types non pris en charge
  signalés), `<base href>`, sous-ressources récupérées sur 8 fils au plus,
  `Page::title`, `Page::link_at`, `Page::fragment_offset`,
  `Page::render_layout_zoomed` ;
- `nav-layout` : `LayoutTree::hit_test`, qui suit les mêmes découpes et
  défilements horizontaux que la peinture ; `Rect::contains`/`intersect` ;
- `nav-paint` : `DisplayList::scaled` pour le zoom et les écrans haute
  densité (texte re-rasterisé à la taille finale) ;
- `nav-cli` : URL en argument et export PNG ;
- `nav-viewer` : barre d'outils dessinée avec la display list du moteur,
  édition complète de l'adresse (sélection, mots, presse-papiers, AltGr),
  liens au clic avec URL au survol, historique, ancres sans rechargement,
  arrêt, pages d'erreur, zoom `Ctrl+±/0`, glisser-déposer de fichiers ;
- `.gitattributes` force LF : sous Windows avec `core.autocrlf=true`, les
  snapshots golden échouaient à cause des fins de ligne CRLF.

Vérifié sous Windows et Linux : `scripts/check.sh` complet ;
pages réelles chargées et rendues par la CLI (example.com, Wikipédia, page
historique du CERN en `http`, résultats DuckDuckGo HTML) ; certificats expirés
et auto-signés refusés ; fenêtres réelles lancées sans argument, sur une URL, un
domaine nu, un fichier local, Wikipédia et un fichier absent, avec le titre
attendu et sans erreur ; composition de la barre d'outils vérifiée au pixel par
les tests `snapshot`. La mise en page reste limitée par le sous-ensemble CSS.

À valider à la main : les interactions dans la fenêtre (clics sur liens et
boutons, saisie et sélection dans la barre d'adresse, AltGr, presse-papiers,
glisser-déposer, boutons précédent/suivant de la souris), que l'outil de
capture n'a pas pu piloter sur la machine de développement.

Reste à faire, par ordre d'utilité :
- compléter le rendu interactif des contrôles de formulaire dans la page (positionnement du curseur/sélection à la souris, états visuels plus riches, `textarea` multi-ligne, `select`) et gérer l'envoi de fichiers (`POST` est désormais pris en charge pour `application/x-www-form-urlencoded`, `multipart/form-data` et `text/plain`) ;
- cookies (sessions, bandeaux de consentement) ;
- onglets ; cache HTTP ; HTTP/2 ;
- étendre `::before`/`::after` : plusieurs images dans un même `content`,
  compteurs déclarés sur les pseudo-éléments eux-mêmes, `attr()` typé et
  pseudo-élément `::marker`.
