# Architecture initiale

## Statut

Ce document décrit la fondation technique du projet et le pipeline réellement
implémenté. Le parsing HTML5 est intégré via `html5ever`, produit un DOM
`nav-dom`, un sous-ensemble CSS calcule des styles, un étage de disposition
calcule des boîtes et rectangles, une display list les traduit en primitives, et
un rasteriseur logiciel headless les peint. `nav-net` charge les documents et
leurs ressources par URL (`file`, `data`, `about:blank`, `http`/`https`), et
`nav-viewer` en fait un navigateur fenêtré (barre d'adresse, liens, historique).
Un compilateur JavaScript expérimental et ses liaisons DOM existent, et
`nav-browser` exécute les scripts classiques d'une page avant la cascade et la
disposition, puis garde leur royaume vivant pour les minuteries et les clics,
sur option et désactivé par défaut. Le moteur CSS complet et le rendu GPU
restent hors périmètre.

La règle directrice est de ne créer une abstraction ou une dépendance que
lorsqu'un besoin concret existe. Les structures décrites comme « futures » dans
ce document sont des orientations, pas du code déjà présent.

## Objectifs de la fondation

La première base doit être :

- compilable avec Rust stable ;
- testable sans réseau, sans GPU et sans affichage ;
- compréhensible en peu de fichiers ;
- extensible sans imposer de choix structurels irréversibles ;
- mesurable dès que des chemins chauds existeront.

Le périmètre effectivement implémenté est le suivant :

1. Workspace Cargo à treize crates.
2. Chargement d'un fichier local en UTF-8 strict, ou d'un document et de ses
   ressources par URL avec décodage des encodages (`nav-net`).
3. DOM minimal en arène avec liens parent/enfants/frères et mutations.
4. Parsing HTML5 via `html5ever`, avec adaptation `TreeSink` vers `nav-dom`.
5. Sous-ensemble CSS via `cssparser` : sélecteurs simples, cascade, styles
   inline, `!important` et feuille de style par défaut du navigateur.
6. Disposition minimale dans `nav-layout` : boîtes bloc/inline/texte, marges,
   remplissages, largeur disponible et hauteur selon le contenu.
7. Mesure et rasterisation du texte dans `nav-text` (police TrueType
   embarquée, métriques partagées, fallback bitmap), display list et
   rasterisation logicielle headless dans `nav-paint` (rectangles, texte,
   export PPM).
8. Orchestration chargement + parsing + styles + layout + rendu dans
   `nav-engine::Page`.
9. Compilateur JavaScript expérimental (`nav-js`) et liaisons DOM
   (`nav-dom-js`), branchés en option par `nav-browser` avant la cascade.
10. Gestion explicite des erreurs de lecture et d'encodage.
10. CLI de diagnostic/rendu qui affiche DOM/styles/layout et peut exporter un
    PPM.
11. Tests unitaires, d'intégration et de CLI.
12. Script de vérification locale avec formatage, lints, tests et build.

## Workspace et responsabilités

```text
nav/
├── Cargo.toml
├── LICENSE
├── crates/
│   ├── nav-engine/
│   │   ├── src/lib.rs
│   │   ├── src/page.rs
│   │   ├── src/source.rs
│   │   ├── tests/page.rs
│   │   └── tests/source.rs
│   ├── nav-dom/
│   │   ├── src/document.rs
│   │   ├── src/node.rs
│   │   └── tests/document.rs
│   ├── nav-html/
│   │   ├── src/lib.rs
│   │   ├── src/sink.rs
│   │   └── tests/html.rs
│   ├── nav-css/
│   │   ├── src/lib.rs
│   │   ├── src/selector.rs
│   │   ├── src/style.rs
│   │   ├── src/stylesheet.rs
│   │   ├── src/tree.rs
│   │   └── tests/cascade.rs
│   ├── nav-text/
│   │   ├── src/lib.rs
│   │   ├── src/bitmap.rs
│   │   └── assets/NotoSans{,-Bold,-Italic,-BoldItalic}.ttf
│   ├── nav-layout/
│   │   ├── src/lib.rs
│   │   ├── src/geometry.rs
│   │   ├── src/tree.rs
│   │   └── tests/layout.rs
│   ├── nav-paint/
│   │   ├── src/lib.rs
│   │   ├── src/display_list.rs
│   │   ├── src/raster.rs
│   │   └── tests/paint.rs
│   ├── nav-net/
│   │   ├── src/lib.rs
│   │   ├── src/address.rs
│   │   ├── src/data.rs
│   │   ├── src/decode.rs
│   │   ├── src/fetch.rs
│   │   └── tests/fetch.rs
│   ├── nav-cli/
│   │   ├── src/main.rs
│   │   ├── src/layout.rs
│   │   ├── src/styles.rs
│   │   ├── src/tree.rs
│   │   └── tests/cli.rs
│   ├── nav-viewer/
│   │   ├── src/main.rs
│   │   ├── src/app.rs
│   │   ├── src/address_bar.rs
│   │   ├── src/chrome.rs
│   │   ├── src/frame.rs
│   │   ├── src/history.rs
│   │   ├── src/pages.rs
│   │   └── src/snapshot.rs
│   ├── nav-dom-js/
│   │   ├── src/lib.rs
│   │   └── src/dom.rs
│   ├── nav-browser/
│   │   ├── src/lib.rs
│   │   ├── src/scripts.rs
│   │   └── tests/scripts.rs
│   └── nav-js/
│       ├── src/lib.rs
│       ├── src/main.rs
│       ├── src/{lexer,parser,ast,resolve}.rs
│       ├── src/{types,infer,ir,reuse}.rs
│       ├── src/{value,heap,number,runtime,reference,exec}.rs
│       ├── src/builtins/{mod,function,object,array,sort,string,number,math,json,console,error}.rs
│       ├── src/{dump,bench}.rs
│       └── tests/{compile,conversions,differential,objects,functions,library,syntax,leaks,native}.rs
├── docs/
└── scripts/check.sh
```

### `nav-engine`

Bibliothèque du moteur. Elle est **headless** : elle ne crée pas de fenêtre,
n'accède pas au GPU et n'écrit pas sur la console.

Responsabilité actuelle :

- `source` : charger un fichier local, vérifier qu'il est en UTF-8 et exposer
  son URL, son chemin éventuel et son contenu ; envelopper un texte déjà décodé
  avec son URL (`Source::from_text`) ;
- `loader` : `PageLoader` récupère un document par URL avec `nav-net`, choisit
  le traitement selon le type MIME (HTML, image ou texte enveloppés dans un
  document généré, erreur `UnsupportedType` sinon) et partage un moteur de
  texte entre toutes les pages ;
- `subresources` : récupérer et décoder feuilles et images sur au plus 8 fils
  d'E/S (`std::thread::scope`), résultats remis dans l'ordre des requêtes ;
  c'est le seul usage de threads du moteur ;
- `page` : charger, parser, calculer les styles, et exposer le document, le mode
  de compatibilité, les erreurs récupérables, les feuilles de style et
  l'arbre de styles ; résoudre l'URL de base (`<base href>`) ; charger les
  feuilles `<link rel="stylesheet">` et décoder les images `<img>` (JPEG, PNG,
  GIF, WebP, ICO) via un `Fetcher` (hors ligne pour `Page::load`) ; détenir le
  moteur de texte partagé par la disposition et la peinture ; construire un
  arbre de disposition et rasteriser à la demande, éventuellement zoomé ;
  refuser les ressources `file:` d'un document qui n'est pas lui-même `file:` ;
  répondre aux questions de l'interface : titre, lien sous un point
  (`link_at`, via `LayoutTree::hit_test`), soumission de formulaire `GET` ou
   `POST` (`form_submission_at`/`form_submission_for_control`, sérialisation des
   contrôles réussis dans l'URL ou dans un corps `FormSubmission`, avec
   `formmethod`/`formenctype`/`formaction` sur le bouton), position d'un
   `#fragment` ; le viewer conserve la valeur des champs texte dans le DOM via
   `set_control_value`. `nav-net::Fetcher::fetch_request` envoie la méthode,
   les en-têtes et le corps ; `PageLoader` et `Browser` ont leurs variantes
   `*_request`, et l'historique du viewer rejoue les `POST`.

Responsabilités futures :

- exposition d'une API de haut niveau pour les applications ;
- aucune dépendance à `winit`, `wgpu` ou à un backend de rendu.

### `nav-dom`

Bibliothèque du DOM. Elle ne dépend ni du moteur, ni de la CLI, ni d'un
parseur.

Responsabilité actuelle :

- arène `Vec<Node>` indexée par `NodeId` ;
- création de nœuds document, doctype, élément, texte et commentaire ;
- liens parent, premier/dernier enfant et frère précédent/suivant ;
- ajout en fin d'enfants, insertion avant un frère, détachement ;
- fusion de texte adjacent et ajout d'attributs manquants ;
- espaces de noms des éléments ;
- rejet explicite des nœuds étrangers, du déplacement de la racine et des
  cycles.

Le parseur HTML produit ce DOM. `nav-dom` reste volontairement sans style,
sans géométrie et sans rendu.

### `nav-html`

Bibliothèque de parsing HTML5. Elle dépend de `nav-dom` et de `html5ever`.

Responsabilité actuelle :

- point d'entrée `parse(&str) -> ParsedDocument` ;
- adaptateur `TreeSink` vers l'arène `nav-dom` ;
- création des éléments, attributs, textes, commentaires et doctypes ;
- fusion des textes adjacents ;
- conservation des espaces de noms des éléments ;
- collecte des erreurs de parsing récupérables ;
- conservation du mode de compatibilité (`QuirksMode`).

Le résultat expose le `Document`, les erreurs et le mode de compatibilité.
`nav-engine` consomme ce crate via `Page`.

### `nav-css`

Bibliothèque de style. Elle dépend de `nav-dom` et de `cssparser`.

Responsabilité actuelle :

- point d'entrée `StyleSheet::parse(&str)` pour une feuille auteur ;
- collecte ordonnée des sources de style : éléments `<style>` et
  `<link rel="stylesheet">` locaux du document ;
- analyse d'un attribut `style` ;
- blocs `@media` avec types `screen`/`all`/`print`, conditions
  `min-width`/`max-width` en pixels et `prefers-color-scheme: dark | light`,
  évalués contre la largeur de viewport et le schéma fournis au calcul des
  styles ;
- sélecteurs de type, universel, id, classe, attribut, descendant et
  combinateurs enfant, adjacent et général (`>`, `+`, `~`) ;
- pseudo-classes `:root`, `:empty`, `:first-child`, `:last-child`,
  `:only-child`, `:first-of-type`, `:last-of-type`, `:nth-child(...)`,
  `:nth-last-child(...)`, `:nth-of-type(...)`, `:nth-last-of-type(...)` (notation
  *An+B* via `cssparser::parse_nth`), `:not(...)` (argument limité à un composé
  simple), `:is(...)` et `:where(...)` (listes de sélecteurs complets, entrées
  invalides ignorées, spécificité du meilleur argument pour `:is()` et nulle
  pour `:where()`), `:has(...)` (sélecteurs relatifs ancrés sur l'élément,
  combinateurs descendant/enfant/frère), `:checked`, `:disabled`, `:enabled`,
  `:hover`, `:focus` et `:active` ; les autres pseudo-classes d'état et
  pseudo-éléments non gérés ne matchent jamais ;
- pseudo-éléments générateurs `::before`/`::after` (et `:before`/`:after`), avec
  une cascade dédiée par nœud, `content` composé de chaînes, `attr()`,
  `counter()`/`counters()` et `url()`, et compteurs résolus dans l'ordre du
  document (`::before` avant les enfants, `::after` après eux) ;
- spécificité, ordre de source, `!important` et priorité des styles inline ;
- propriétés `display`, `position` avec `top`/`right`/`bottom`/`left`, `float` (`left`/`right`/`none`) et `clear` (`left`/`right`/`both`/`none`), `color`,
  `background-color`, `background-image` (`linear-gradient()` ou `url()`,
  première couche seulement) avec `background-size`, `background-position`,
  `background-repeat`, le raccourci `background` (couleur, image, position,
  taille après `/`, répétition), `object-fit`, `object-position`,
  `aspect-ratio` et `z-index`,
  `border-radius` avec rayons px et pourcentages, `font-size`, `font-weight`,
  `font-style`,
  `min-height`/`max-height` en px ou `vh`, `line-height`, `width`,
  `height`, `min-width`, `max-width`, `margin`, `padding`, `border` et ses
  variantes par côté, `overflow`, `overflow-x` et `overflow-y` avec découpe par axe, `text-align`,
  `letter-spacing`, `text-transform`, `text-decoration`, `outline` et
  `outline-offset`, `box-sizing`, `white-space`, `vertical-align`, les propriétés de conteneur
  flex `flex-direction`, `flex-wrap`, `justify-content` et `align-items`, et
  les propriétés de grille `grid-template-columns`, `grid-template-rows`,
  `grid-column`, `grid-row`, `grid-template-areas`, `grid-area`,
  `grid-auto-flow`, `justify-items` et `justify-self` (lignes explicites,
  nombres négatifs, `span`, zones nommées et remplissage `row`/`dense`) ;
- propriétés personnalisées `--x` héritées et `var(--x, fallback)` substitué
  paresseusement au calcul des styles, avec échec propre si une référence est
  introuvable ; les valeurs sont stockées en deltas chaînés (valeurs locales et
  parent partagé) afin de ne pas recopier la table complète sur chaque élément ;
- valeurs en pixels et fonctions mathématiques `calc()`, `min()`, `max()` et
  `clamp()` avec `+`, `-`, `*`, `/` et parenthèses ; les pourcentages sont
  acceptés pour les propriétés dimensionnées (`width`, `height`,
  `min-width`/`max-width`, `top`/`right`/`bottom`/`left`, `flex-basis`) et les
  `rem` partout où une longueur est attendue, résolus contre la taille de
  police racine ; `font-size` en `px`, `em`, `rem` ou pourcentage et
  `line-height` en `normal`, facteur sans unité, `px`, `em`, `rem` ou
  pourcentage ; pourcentages pour `width`, `min-width` et `max-width` ; marges
  automatiques horizontales résolues par le layout ; couleurs nommées,
  hexadécimales, `rgb()`/`rgba()` ou `transparent` ;
- feuille de style par défaut du navigateur ;
- index des règles par id, classe, type ou sélecteur universel du composé le
  plus à droite, afin de ne tester que les règles candidates pour chaque
  élément ;
- `StyleTree` en `Vec` dense indexé par `NodeId`, styles égaux dédupliqués,
  avec héritage des propriétés héritées.

`cssparser` fournit uniquement la couche lexicale et syntaxique. La cascade,
les sélecteurs et les valeurs typées sont implémentés dans `nav-css`.

Limites volontaires : pas de pseudo-classes au-delà de la liste ci-dessus, pas
d'attributs avec opérateurs autres que `=`, pas de conditions `@media` autres
que `min-width`/`max-width` en pixels et `prefers-color-scheme: dark | light`,
`min()`/`max()` limités à quatre
arguments et `clamp()` à trois, pas d'unités autres que `px`, pourcentage et
`rem` dans les fonctions mathématiques, pas de `em` en dehors de `font-size` et
`line-height`, pas de pourcentages en dehors des propriétés dimensionnées et
des fonctions mathématiques pour celles-ci, pas de `@property`, et pas de
chargement des feuilles distantes, de `@import` ou des URL encodées.
Les déclarations et règles non reconnues sont ignorées.

### `nav-cli`

Binaire `nav`. Il est le seul endroit où les arguments, la sortie standard,
la sortie d'erreur et les codes de sortie sont gérés.

Il dépend de `nav-engine`, jamais l'inverse. Cette séparation permet de tester
le moteur sans processus externe et de remplacer plus tard la CLI par une
application graphique sans toucher au moteur.

La CLI charge la page via `nav-engine`, affiche un résumé (taille, mode de
compatibilité, nombre d'erreurs de parsing, nombre de feuilles de style auteur),
l'arbre DOM indenté, les styles calculés de chaque élément, puis l'arbre de
disposition (viewport fixe de 800 px). Les messages de parsing récupérables
sont écrits sur la sortie d'erreur.

### `nav-js`

Compilateur JavaScript expérimental (étapes M6a à M6u de
[`compilation.md`](compilation.md)), hors du cœur du moteur : `nav-dom-js` et
`nav-browser` en dépendent, `nav-engine` non. Il ne dépend d'aucune autre crate
de rendu du workspace. Le navigateur ne l'utilise que sur option, par
`nav-browser`.

C'est la seule crate du workspace où du code `unsafe` est possible : elle
remplace `unsafe_code = "forbid"` par `deny`, et seul `src/native.rs`
l'autorise, pour exécuter le code machine généré par Cranelift.

- `lexer`, `parser` : sous-ensemble volontairement restreint (valeurs
  primitives, objets et tableaux, fonctions comme valeurs et fermetures,
  `let`/`const`, `if`, `while`, `for`). Tout ce qui sort du sous-ensemble est
  refusé avec `ErrorKind::Unsupported`, jamais approché ;
- `resolve` : résolution des noms après le parsing, portées et zone morte
  temporelle de JavaScript, et choix des variables capturées par les
  fermetures, qui vivront dans des cellules ;
- `infer` : inférence de types par signature d'appel, jusqu'à un point fixe ;
  une spécialisation par combinaison de types d'arguments, au plus 8 par
  fonction, puis une version générique ;
- `ir` : IR typé, opérations typées et conversions implicites rendues
  explicites, opérations dynamiques pour les unions ;
- `reuse` : réutilisation des spécialisations chaîne décrite dans
  [`dream.md`](dream.md) ;
- `reference`, `exec` : interprète de référence non typé et interprète de
  l'IR, qui vérifie chaque type promis par l'inférence ;
- `heap` : objets, tableaux, fonctions et cellules des variables capturées,
  comptés par références et libérés dès leur dernière référence, avec une
  passe de cycles ; sémantique des propriétés d'ECMAScript pour les objets
  ordinaires, les tableaux et les fonctions ;
- `builtins` : fonctions intégrées et objets globaux (`Math`, `JSON`,
  `console`, `Object`, `Array`, `String`, `Number`, `Promise`…), un
  sous-module par domaine ; les méthodes héritées sont trouvées par nom
  plutôt que rangées dans des prototypes, et le tri est le TimSort de V8
  porté pas à pas. `promise` tient aussi la file des microtâches, racine du
  tas, que les deux interprètes vident après le code de premier niveau ;
- `native` : code machine Cranelift pour les spécialisations dont toutes les
  valeurs sont des nombres, des booléens, `undefined` ou `null` ; les autres
  restent interprétées ;
- `bench`, binaire `nav-js` : `dump`, `run`, `batch` (plusieurs scripts dans
  un seul processus, chacun exécuté de trois façons, pour comparer avec un
  autre moteur) et `bench`, qui
  compare l'interprète de référence, l'interprète typé et le code natif, et
  rapporte la mémoire.

### `nav-dom-js`

Liaisons DOM (étape M6t de [`compilation.md`](compilation.md)) : `Page`
analyse un document avec `nav-html` et exécute ses scripts dans un royaume
`nav-js` dont l'hôte est le document (`Node`, `Document`, `Element`,
`Text`…), avec `nav-css` pour `querySelector`. `Page::from_document` accepte
aussi un document déjà parsé. Deux coutures servent `nav-browser` :
`take_document`, qui termine le royaume et rend l'arbre, et `copy_document`,
qui copie l'arbre en gardant le royaume vivant ; la copie conserve les
`NodeId`, donc la disposition et les cibles d'événements nomment toujours
les nœuds du royaume. `advance`, `next_timeout`, `click_node` et
`dispatch_document` y ajoutent les minuteries et les événements. L'invariant 7
de `compilation.md` permet ce branchement sur option, désactivé par défaut
tant que le cache statique (M2) n'est pas fait. Ce que Chromium ferait d'une
`DOMException`, et les membres que les navigateurs ont et qui ne sont pas
écrits, sont refusés.

### `nav-browser`

Première tranche d'intégration : elle analyse une page une seule fois avec le
drapeau de scripting activé, collecte ses `<script>` classiques dans l'ordre du
document, les exécute dans un royaume `nav-dom-js` dont le document est l'arbre
du moteur, copie l'arbre muté pour construire la `nav-engine::Page`, puis
garde le royaume vivant. Les styles, la disposition et le rendu sont donc
calculés après les scripts, et recalculés entièrement après chaque changement
ultérieur : `ScriptedPage::advance` fait avancer l'horloge des minuteries,
`click_node` distribue un clic et `dispatch_document` déclenche
`DOMContentLoaded`/`load`. Les lignes de console et les erreurs sont
accumulées au fil de ces appels.

Ce qui est volontairement absent de cette tranche :

- les modules (`type="module"` est signalé comme non pris en charge) ;
- `document.write`, `defer`/`async` : `DOMContentLoaded` et `load` sont
  déclenchés juste après le parsing, pas selon les règles de chargement des
  ressources ;
- les coordonnées et modificateurs des clics ;
- toute invalidation fine : chaque changement de DOM exige un nouveau calcul
  complet des styles et de la disposition.

`nav-browser` est la seule crate qui connaît à la fois `nav-engine` et
`nav-dom-js`. La CLI l'active avec `--scripts` ; le viewer avec `--scripts` ou
`NAV_SCRIPTS=1`, désactivé par défaut, et n'imprime le journal des scripts
(console et erreurs) qu'avec `--script-log` ou `NAV_SCRIPT_LOG=1`.

### `nav-net`

Chargement des ressources, sans dépendance vers le reste du moteur :

- `Fetcher` : `file:` (avec index HTML des dossiers), `data:` (RFC 2397,
  base64 tolérant), `about:blank` et, en ligne, `http`/`https` via `ureq`
  (HTTP/1.1, redirections, gzip, délais de 10 s à la connexion et 30 s au
  total, 32 Mio par ressource). Le TLS passe par `rustls` avec le fournisseur
  `ring`, qui ne demande qu'un compilateur C (contrairement à `aws-lc-rs`), et
  les racines Mozilla de `webpki-roots`. Les statuts HTTP d'erreur ne sont pas
  des erreurs : leur corps est rendu. `Fetcher::offline` n'ouvre jamais de
  socket, ce qui garde `Page::load` et les tests déterministes ;
- `decode_html` / `decode_text` : BOM, `charset` HTTP, `<meta charset>` (ou
  `@charset`), puis UTF-8, avec repli windows-1252 pour du HTML non UTF-8, via
  `encoding_rs` ;
- `parse_address` : interprétation de la barre d'adresse (URL, chemins
  Windows/Unix, chemins relatifs existants, `localhost` et IP en `http`,
  domaines nus en `https`, recherche DuckDuckGo HTML sinon).

Les tests HTTP utilisent un petit serveur sur la boucle locale : ils ne
dépendent pas d'Internet.

### `nav-viewer`

Navigateur fenêtré, adaptateur périphérique au-dessus de `nav-engine` :

- `app` : boucle d'événements `winit`, navigation (empilement, rechargement,
  parcours de l'historique, ancres sans rechargement), chargement sur un fil
  dédié qui renvoie la `Page` par `EventLoopProxy` (un identifiant écarte les
  résultats périmés), zoom, défilement, raccourcis ;
- `address_bar` : modèle d'édition de la barre d'adresse (curseur, sélection,
  mots), indépendant de l'affichage ;
- `chrome` : géométrie, rendu et hit-test de la barre d'outils ; rectangles et
  texte passent par la display list du moteur, les icônes sont des traits
  anticrénelés (la police embarquée n'a pas de flèches) ;
- `frame` : composition dans le tampon `softbuffer` ; la page n'est repeinte
  que si sa clé (génération, taille, zoom, défilements) change ;
- `history`, `pages` : historique de session et pages générées (accueil,
  erreurs) ;
- `snapshot` (tests) : composition headless d'une frame complète vérifiée au
  pixel près, exportable en PNG avec `NAV_SNAPSHOT_DIR`.

### `nav-text`

Bibliothèque de texte. Elle ne dépend d'aucun autre crate du workspace et
fournit l'unique source de vérité pour les métriques de texte.

Responsabilité actuelle :

- `TextEngine` avec deux backends : TrueType via `fontdue` (quatre faces Noto
  Sans embarquées) et bitmap 5x7 déterministe pour les tests ; Noto Sans est la
  famille que `system-ui` résout couramment sous Linux via fontconfig, ce qui
  rapproche les métriques de celles de Firefox ;
- avance d'un caractère, largeur d'une chaîne (avec crénage quand la police le
  fournit), métriques verticales (`ascent`, `descent`, `line_gap`) ;
- rasterisation d'un caractère en masque de couverture 8 bits, avec offset
  horizontal et distance au-dessus de la ligne de base ;
- partage du même moteur par `nav-layout` et `nav-paint` via `nav-engine::Page`
  et la display list, afin que mesure et peinture ne divergent jamais ;
- polices embarquées parsées une seule fois par processus et partagées via
  `Arc`, pour que la création d'un `TextEngine` reste peu coûteuse.

Limites volontaires : aucune mise en forme complexe (shaping), pas de bidi, pas
de ligatures, pas de sélection de police par famille. Le poids et le style sont
mappés sur les quatre faces embarquées (`regular`, `bold`, `italic`,
`bold-italic`) via `TextStyle::face`.

### `nav-layout`

Bibliothèque de disposition. Elle dépend de `nav-dom`, `nav-css` et `nav-text`.

Responsabilité actuelle :

- construction d'un arbre de boîtes à partir du DOM et du `StyleTree` ;
- boîtes bloc, inline, texte, blocs anonymes pour les mélanges inline/bloc et
  boîtes `inline-block` (conteneur bloc au niveau inline, largeur
  shrink-to-fit quand elle est automatique) ;
- calcul de la largeur disponible, des marges, des bordures et des remplissages ;
- empilement vertical des blocs avec effondrement des marges verticales
  adjacentes : le plus grand positif et le plus petit négatif l'emportent, les
  marges d'un bloc vide sans bordure ni remplissage se traversent, et un parent
  sans bordure/remplissage effondre sa marge avec celle de son premier enfant
  (ou de son dernier enfant quand sa hauteur est automatique) ;
- flottants gauche/droite de largeur explicite ou shrink-to-fit ; les lignes inline
  réduisent leur largeur au contact du flottant, et `clear` avance les blocs sous
  les flottants ciblés ;
- mise en ligne du texte avec les avances et métriques fournies par
  `nav-text` : effondrement des espaces blancs, suppression des espaces en
  début/fin de ligne, césure caractère par caractère des mots trop longs et
  retours à la ligne explicites via `<br>` ;
- contexte de mise en ligne partagé par les boîtes inline imbriquées, avec
  marges/remplissages/bordures horizontaux ;
- alignement horizontal des lignes inline (`text-align`) dans chaque bloc ;
- modèle `content-box` par défaut et `border-box` via `box-sizing` ;
- contraintes `min-width`/`max-width` en px ou pourcentage, appliquées après
  `box-sizing`, avec priorité à `min-width` en cas de conflit ;
- `min-height`/`max-height` en px ou `vh` sur les blocs, appliqués à la hauteur
  de contenu avec priorité à `min-height` en cas de conflit ;
- `display: inline-block` : boîte atomique au niveau inline, contenu disposé
  comme un conteneur bloc, largeur explicite ou approximation shrink-to-fit
  bornée à l'espace disponible ;
- `display: contents` : l'élément ne génère pas de boîte, ses enfants sont
  promus dans le contexte de formatage du parent (y compris flex/grid), la
  racine étant traitée comme un bloc ;
- conteneurs `display: flex` :
  `flex-direction: row | row-reverse | column | column-reverse`,
  `flex-wrap: nowrap | wrap | wrap-reverse`, `justify-content` (`flex-start`,
  `flex-end`, `center`, `space-between`, `space-around`, `space-evenly`),
  `align-items` (`flex-start`, `flex-end`, `center`, `stretch`),
  `align-self` (mêmes valeurs plus `auto`), `flex-grow`, `flex-shrink`,
  `flex-basis`, le raccourci `flex`, `gap`/`row-gap`/`column-gap` et `order` ;
  les items partent de leur `flex-basis` défini, sinon de leur taille explicite
  ou max-content, `order` les réordonne, l'espace libre est réparti
  selon `flex-grow`, le débordement est réduit selon `flex-shrink`, les gaps
  espacent les items et les lignes, `align-self` surcharge l'alignement
  transversal du conteneur, `stretch` étire la dimension transversale
  automatique, les espaces blancs isolés ne deviennent pas des items, et les
  lignes sont étirées transversalement comme avec `align-content: stretch` ;
- conteneurs `display: grid` : `grid-template-columns` et
  `grid-template-rows` (et le raccourci `grid-template` lignes `/` colonnes,
  avec zones nommées) avec des pistes en `px`, pourcentages, `fr`, `auto`
  (ainsi que `min-content`/`max-content`, traités comme `auto`) ou expressions
  `calc()`/`min()`/`max()`/`clamp()`, `repeat(n, …)`,
  `repeat(auto-fill/auto-fit, …)`, `minmax(min, max)` (le minimum est réservé)
  et `fit-content()` (approximé), `grid-template-areas` avec placement par nom
  via `grid-area` et le
  raccourci `grid-area` par lignes ; les items sont placés
  automatiquement ligne par ligne, `grid-column`/`grid-row` peuvent demander
  `span N` ou des numéros de ligne explicites (négatifs compris, `1 / -1`
  couvrant toute la grille), `gap` espace les pistes, `justify-content`
  répartit l'espace libre entre des colonnes fixes (`flex-start`, `flex-end`,
  `center`, `space-between`, `space-around`, `space-evenly`), les colonnes `fr` et
  `auto` se partagent l'espace libre,
  les lignes `fr` se partagent la hauteur définie du conteneur et les lignes
  automatiques prennent la hauteur de leur contenu ; les items à hauteur
  automatique sont étirés à la hauteur de leur cellule ;
- positionnement basique : les boîtes `absolute` et `fixed` sortent du flux et
  ne contribuent plus à la taille de leur parent ; une boîte absolue se résout
  contre la boîte de remplissage de l'ancêtre positionné le plus proche (ou le
  viewport à défaut), une boîte fixe contre le viewport ; `top`/`left` priment
  sur `bottom`/`right`, une boîte sans décalage garde sa position statique, les
  décalages de `position: relative` sont appliqués après la disposition et une
  largeur automatique sans encarts opposés utilise une approximation
  shrink-to-fit ; les boîtes `fixed` sont recadrées au viewport au moment de la
  peinture/du hit-testing pour rester visibles pendant le défilement ;
- marges automatiques horizontales : l'espace libre est réparti entre les côtés
  `auto` (centrage quand les deux le sont), y compris après une limitation par
  `max-width` ; les marges automatiques verticales valent zéro dans le flux
  normal ;
- `white-space: nowrap` pour empêcher le retour à la ligne du texte ;
- `vertical-align` inline : `baseline`, `middle`, `top`, `bottom`, `sub`,
  `super` et longueurs px ;
- boîtes remplacées pour les images locales : dimensions intrinsèques, mise à
  l'échelle par `width`/`height` CSS en conservant le ratio quand une seule
  dimension est fixée, marges/bordures/remplissages usuels ;
- rectangles de contenu, de bordure (content + padding + border) et de marge.

Limites volontaires : l'effondrement des marges couvre les frères adjacents,
les blocs vides et les marges d'un parent avec son premier/dernier enfant, mais
ne traverse pas encore un premier ou dernier enfant vide qui relierait
plusieurs groupes de marges ; les floats restent un MVP : pas de formes, de
contexte de formatage indépendant complet, ni de placement complexe entre
plusieurs floats (leurs exclusions s'appliquent aux lignes suivantes du même
contexte de formatage, hors de leur conteneur non-BFC, et une ligne entièrement
couverte par un flottant passe dessous) ; pas de shaping/bidi du texte,
pas de fond inline répété par ligne, pas de style de bordure autre que `solid`/`dashed`/`dotted` (hors `outline`, toujours plein),
et `text-align` ne déplace pas encore une boîte
`inline-block` comme un tout (son contenu interne n'est pas ré-aligné avec
elle). Grid reste minimal : pas de noms de lignes, `auto-fit` ne replie pas les
pistes vides, le nombre de répétitions ne tient pas compte des pistes voisines,
les zones de `grid-template-areas` doivent être rectangulaires et
`grid-auto-flow` se limite au flux en ligne (`row`, `dense`), sans mode
`column`. `justify-items`/`justify-self` alignent horizontalement
les items de largeur définie (et le texte, dimensionné à son contenu) dans leur
cellule ; un bloc à largeur automatique reste étiré. Le positionnement résout les boîtes absolues contre l'ancêtre positionné
le plus proche, applique les décalages de `position: relative` après coup et
approxime une taille shrink-to-fit pour les largeurs automatiques. La peinture
applique un ordre d'empilement simplifié pour `z-index` (enfants directs :
négatifs, flux normal, positionnés `auto`/`0`, positifs croissants) ;
`position: sticky` reste dans le flux et décale la boîte (et sa sous-arborescence)
au moment de la peinture et du hit-testing selon le défilement, en la maintenant
dans son bloc conteneur ; seul l'axe vertical (`top`/`bottom`) est pris en charge.
Flexbox couvre le sous-ensemble `row`/`column`, retour à la ligne, `justify-content`, `align-items`, `align-self`, `flex-grow`/`flex-shrink`/`flex-basis`, le raccourci `flex`, `gap`, les marges automatiques et `order`, mais pas `align-content`, l'alignement sur la ligne de base ni la prise en compte des tailles min-content lors de la compression.

### `nav-paint`

Bibliothèque de peinture headless. Elle dépend de `nav-layout`, `nav-css` et
`nav-text`.

Responsabilité actuelle :

- construction d'une display list à partir de l'arbre de disposition ;
- transport du moteur de texte utilisé par la disposition, pour que paint
  rasterise les mêmes glyphes avec les mêmes avances ;
- peinture des fonds (`background-color`, `background-image` sous forme de
  `linear-gradient()` et `background` couleur unie) sur la
  border box, avec coins arrondis simples sur fonds et images ;
- couleur d'effacement du canvas issue du fond calculé de `html`, ou de `body`
  si celui de `html` est transparent ;
- API `Page::render_layout_with_background` pour peindre un layout construit
  avec un viewport CSS non standard en conservant la couleur de canvas calculée
  pour ce même viewport ;
- peinture des bordures `solid`/`dashed`/`dotted` côté par côté, chacune avec sa propre couleur ; `box-shadow` interne/externe par distance signée (flou lissé) ;
- peinture des contours `outline: <largeur> solid <couleur>` avec `outline-offset`, hors du border box, sans effet sur la disposition et en suivant le rayon du `border-radius` ;
- peinture des décorations de texte (`underline`, `overline`, `line-through`) propagées aux descendants et des transformations de casse appliquées à la mesure ;
- clipping des descendants à la padding box pour `overflow`, `overflow-x` et `overflow-y` ; les valeurs `auto`/`scroll` découpent et acceptent des offsets horizontaux par conteneur ;
- peinture de barres de défilement superposées (barre verticale de la page à droite, barre horizontale au bas de chaque conteneur scrollable) après la display list, sans affecter la largeur disponible ;
- calcul des positions de snap horizontales pour `scroll-snap-type: x mandatory | proximity` et `scroll-snap-align: start | center | end` sur enfants directs des conteneurs scrollables ; le viewer réutilise le layout courant pour le hit-test et avance au prochain point dans le sens du geste pour `mandatory` ;
- peinture du texte avec les masques de couverture fournis par `nav-text`
  (TrueType par défaut, bitmap 5x7 pour les tests), repositionnés sur la ligne
  de base avec un demi-interligne dérivé de `line-height` ;
- peinture des images décodées, mises à l'échelle par moyennage pondéré de la
  zone source couverte par chaque pixel de destination (lissage des réductions
  et interpolation des agrandissements) puis mélangées avec l'alpha ;
- rasterisation logicielle RGBA dans un `Canvas` ;
- clipping implicite au viewport du canvas ;
- export PPM (P6).

Limites volontaires : scroll snap limité à l'axe horizontal, enfants directs,
alignements start/center/end et seuil de proximité fixe de 24 px ; pas de snap
vertical ni de `scroll-margin`/`scroll-padding`. Pas de shaping/bidi, pas
de dégradés radiaux, répétés ou en plusieurs couches, pas de SVG, pas de
style de bordure autre que `solid`/`dashed`/`dotted` ; `object-fit` simplifié (recadrage par
rectangle source, rayon de bordure seulement si l'image remplit la boîte),
`scroll`/`auto` découpent le contenu et affichent une barre superposée. Le
défilement reste limité à la molette/clavier, aux offsets horizontaux par
conteneur, au glisser du pouce et au clic sur la piste, sans blending complexe
au-delà de l'alpha simple ni rendu GPU/fenêtre.

### Dépendances actuelles

```text
nav-cli, nav-viewer ──▶ nav-engine ──▶ nav-net ──▶ url, encoding_rs, ureq (rustls/ring)
nav-cli ──▶ nav-engine ──▶ nav-html ──▶ nav-dom ──▶ std
                        ├──▶ nav-css ──▶ nav-dom
                        │            └──▶ cssparser
                        ├──▶ nav-text ──▶ fontdue
                        ├──▶ nav-layout ──▶ nav-dom
                        │              ├──▶ nav-css
                        │              └──▶ nav-text
                        ├──▶ nav-paint ──▶ nav-layout
                        │              ├──▶ nav-css
                        │              └──▶ nav-text
                        └──▶ nav-dom
nav-html ──▶ html5ever
nav-engine ──▶ image
nav-viewer ──▶ winit, softbuffer, arboard
nav-browser ──▶ nav-engine, nav-dom-js, nav-html, nav-dom, nav-js, nav-net
nav-dom-js ──▶ nav-js, nav-dom, nav-html, nav-css
nav-js ──▶ cranelift-{codegen,frontend,jit,module,native} (hors du cœur : seul nav-browser l'active, sur option)
```

`html5ever`, `cssparser`, `image`, `fontdue`, `url`, `encoding_rs`, `ureq`,
`rustls`, `winit`, `softbuffer` et `arboard` sont les dépendances externes
directes de production. Les crates `cranelift-*` le sont aussi, mais seulement
pour `nav-js`, que le cœur du moteur n'utilise pas et que `nav-browser` active
seulement quand on demande les scripts. Le `Cargo.lock` est versionné, car le
projet produit une application.

## Dépendances externes

| Crate | Usage | Décision |
|---|---|---|
| `html5ever` | Tokenizer et constructeur d'arbre HTML5 | Intégré dans `nav-html` via un adaptateur `TreeSink` |
| `cssparser` | Syntaxe CSS | Intégré dans `nav-css` comme couche lexicale, pas comme moteur CSS complet |
| `image` | Décodage JPEG/PNG/GIF/WebP/ICO | Intégré dans `nav-engine` pour les `<img>`, quelle que soit leur origine |
| `fontdue` | Rasterisation TrueType/OpenType | Intégré dans `nav-text` ; la police Noto Sans est embarquée |
| `url` | URL WHATWG, résolution des références | Intégré dans `nav-net`, réexporté par `nav-engine` |
| `encoding_rs` | Encoding Standard (celui de Firefox) | Intégré dans `nav-net` pour décoder HTML et CSS |
| `ureq` | Client HTTP/1.1 synchrone, redirections, gzip | Intégré dans `nav-net` ; préféré à `reqwest` pour éviter un runtime asynchrone |
| `rustls` + `ring` + `webpki-roots` | TLS sans OpenSSL, racines Mozilla | Fournisseur `ring` choisi car `aws-lc-rs` exige CMake/NASM sous Windows |
| `winit` | Fenêtrage multiplateforme | Intégré dans `nav-viewer` |
| `softbuffer` | Présentation logicielle dans une fenêtre | Intégré dans `nav-viewer` |
| `arboard` | Presse-papiers texte | Intégré dans `nav-viewer`, sans la fonction image (`default-features = false`) |
| `cranelift-*` | Génération de code machine à la volée | Intégré dans `nav-js` (M6b) ; préféré à LLVM pour sa vitesse de compilation et à WebAssembly/wasmtime pour éviter une cage et une dépendance plus lourdes |
| `selectors` | Sélecteurs CSS | Non utilisé : les sélecteurs du sous-ensemble sont implémentés dans `nav-css` |
| `wgpu` | Rendu GPU | Différé ; le rendu viendra après la disposition et la display list |
| `markup5ever_rcdom` | DOM de test de html5ever | À éviter en production : structure explicitement non supportée |

Points de vigilance :

- `html5ever` ne fournit pas de DOM utilisable par un moteur ; l'adaptateur
  `TreeSink` implémenté dans `nav-html` construit notre arène.
- `cssparser` ne fournit ni cascade, ni sélecteurs, ni valeurs typées.
- `fontdue` mesure et rasterise des glyphes, mais ne fait ni shaping, ni bidi,
  ni sélection de police par famille.
- `wgpu` ne fournit ni texte, ni primitives 2D de haut niveau.
- `cssparser` et `selectors` sont sous MPL-2.0, comme le code original de Nav ;
  les notices devront être conservées et les fichiers modifiés publiés lors
  d'une distribution.

## Architecture cible

Le pipeline est organisé en étages qui produisent chacun une valeur possédée :

```text
Source
  │
  ▼
Document (DOM)
  │
  ▼
StyleTree
  │
  ▼
LayoutTree
  │
  ▼
DisplayList
  │
  ▼
Rendu
```

Les étages amont ne dépendent jamais des étages aval. Le rendu et la plateforme
sont des adaptateurs périphériques, ce qui permet de tester tout le cœur du
moteur en mode headless.

Découpage cible indicatif, à confirmer par les besoins concrets :

```text
application / nav-cli
        │
        ├──▶ nav-engine ──▶ nav-html ──▶ nav-dom
        │                 ├──▶ nav-css  ──▶ nav-dom
        │                 └──▶ nav-layout ──▶ nav-dom, nav-text
        │
        └──▶ nav-platform ──▶ nav-render ──▶ display list
```

`nav-dom`, `nav-html`, `nav-css`, `nav-layout` et `nav-paint` existent déjà
avec des sous-ensembles réels et testés. Les autres crates (`nav-platform`,
`nav-text`, et un éventuel backend fenêtre/GPU) ne seront créées qu'au moment
où elles contiendront du code réel.

## Structures de données

### Source (implémentée)

```rust
pub struct Source {
    path: PathBuf,
    text: String,
}
```

- fichier local uniquement ;
- UTF-8 uniquement pour l'instant ;
- le contenu est possédé par `Source` ;
- `SourceError` distingue une erreur de lecture d'un contenu non UTF-8.

Le passage à un système de chargement réseau ou à une détection d'encodage
HTML étendra cette structure ; il n'est pas anticipé inutilement aujourd'hui.

### DOM (implémenté dans `nav-dom`)

```rust
pub struct Document {
    nodes: Vec<Node>,
    root: NodeId,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct NodeId(NonZeroU32);

pub struct Node {
    parent: Option<NodeId>,
    first_child: Option<NodeId>,
    last_child: Option<NodeId>,
    previous_sibling: Option<NodeId>,
    next_sibling: Option<NodeId>,
    data: NodeData,
}

pub enum NodeData {
    Document,
    Doctype(Doctype),
    Element(Element),
    Text(Box<str>),
    Comment(Box<str>),
}

pub struct Element {
    namespace: Box<str>,
    name: Box<str>,
    attributes: Box<[Attribute]>,
}

pub struct Attribute {
    name: Box<str>,
    value: Box<str>,
}

pub struct Doctype {
    name: Box<str>,
    public_id: Box<str>,
    system_id: Box<str>,
}
```

API actuelle :

- `Document::new`, `root`, `node`, `children` ;
- `create_element`, `create_element_in_namespace`, `create_text`,
  `create_comment`, `create_doctype` ;
- `append_child`, `insert_before`, `detach`, `append_text`,
  `add_attributes_if_missing` ;
- `Element::namespace`, `name`, `attributes`, `attribute` ;
- `Attribute::new`, `name`, `value` ;
- `Doctype::name`, `public_id`, `system_id`.

Les mutations vérifient leurs entrées et renvoient `TreeError`. Un nœud d'un
autre document est rejeté, la racine ne peut pas être déplacée, l'insertion
avant la racine est refusée et un déplacement qui créerait un cycle est rejeté.
Ajouter un nœud déjà attaché le détache d'abord de son ancien parent.
`append_text` et `add_attributes_if_missing` sont des primitives utilisées par
l'adaptateur HTML pour respecter les exigences de `TreeSink`.

Choix :

- arène contiguë `Vec<Node>` ;
- `NodeId` est un index typé, pas un pointeur ;
- `Option<NodeId>` utilise la niche de `NonZeroU32` et reste compact ;
- liens parent, enfants et frères pour les opérations de construction d'arbre ;
- `NodeData` en enum : un élément HTML est une donnée, pas un type Rust
  distinct ;
- les espaces de noms des éléments sont conservés sous forme de chaînes ;
- pas de style ni de géométrie dans le DOM ;
- pas de `Rc<RefCell<...>>` et pas de références auto-référentes.

Les noms et textes sont d'abord stockés en `Box<str>`. L'internement des noms
et le stockage par plages dans la source seront évalués par benchmark avant
d'être introduits.

### Style (implémenté dans `nav-css`)

```rust
pub struct StyleTree {
    // Un style par valeur distincte, partagé par les nœuds qui calculent le
    // même résultat.
    styles: Vec<ComputedStyle>,
    // Un index dans `styles` par emplacement de l'arène.
    style_ids: Vec<u32>,
}

pub struct ComputedStyle {
    display: Display,
    color: Color,
    background_color: Color,
    background_image: Option<Box<LinearGradient>>,
    font_size: f32,
    font_weight: FontWeight,
    line_height: LineHeight,
    margin: Edges,
    padding: Edges,
}
```

Le style est une couche séparée. Cette séparation permet de recalculer ou
d'invalider le style sans modifier la structure du DOM. Le `StyleTree` est
calculé une fois par `Page::load` et stocké sous forme de deux `Vec` denses
indexés par l'emplacement du nœud dans l'arène : les styles distincts en
`Arc<ComputedStyle>`, puis un identifiant `u32` par nœud, y compris les nœuds
texte. La déduplication divise la mémoire par plus de vingt sur les pages
mesurées (794 styles pour 18 633 nœuds sur `chatprime`). Le `Vec` évite les
seaux et le hachage d'une `HashMap`, et le comptage de références permet au
layout de partager le style sans le recopier. L'arbre est immuable pour
l'instant ; une future mutation devra copier le style partagé avant de le
modifier.

### Programmation CSS (implémenté dans `nav-css`)

```rust
pub struct StyleProgram {
    // Règles aplaties : plages dans les arènes de sélecteurs, déclarations
    // et conditions media, plus l'origine et la feuille source.
    rules: Vec<CompiledRule>,
    selectors: Vec<Selector>,
    declarations: Vec<CompiledDeclaration>,
    media: Vec<MediaCondition>,
    // id / classe / tag / universel -> indices de règles candidates.
    index: StyleIndex,
    // CSS brut de chaque feuille, conservé pour le CSSOM et le debug.
    sources: Vec<Arc<str>>,
}
```

`StyleSheet` reste la représentation du parseur : elle porte ses règles et sa
source, et sert à compiler un `StyleProgram`. `Page` ne conserve pas l'AST après
la compilation : il garde le programme compilé, qui sert à la cascade initiale
comme aux restyles. `Page::stylesheet_count()` donne le nombre de feuilles
auteur et `Page::styles_for_viewport(width)` réévalue les conditions `@media`
sur l'IR sans reparser le CSS, en conservant le schéma de couleurs courant ;
`Page::set_prefers_dark` et `Page::set_viewport_width` restilisent la page
en place.

L'index par compound le plus à droite est construit une fois avec le programme.
Les déclarations sont stockées dans une arène plate et `Declaration` fait
40 octets : les variants `Custom` et `Pending`, seuls à posséder deux `String`,
partagent un `CustomDeclaration` boxé. Les noms et valeurs `--*` sont internés
en `Arc<str>` par le programme, puis réutilisés par `CustomProperties`. Les
listes internes des sélecteurs et des compounds sont des `Box<[T]>`, sans
capacité réservée inutile. L'arène d'opérations de sélecteurs et les spans
source restent à évaluer après mesure.

Le calcul applique, dans l'ordre : la feuille par défaut du navigateur, les
feuilles auteur des éléments `<style>`, puis l'attribut `style` de l'élément.
Les déclarations sont triées par `!important`, origine, spécificité et ordre de
source. Les propriétés héritées (`color`, `font-size`, `font-weight`,
`font-style`, `line-height`, `letter-spacing`, `text-transform`) partent du
style du parent ;
les autres repartent des valeurs initiales. Les `em`/pourcentages de
`font-size` sont résolus contre la taille du parent et les `rem` contre la
taille calculée de l'élément racine ; un `rem` dans la `line-height` de la
racine utilise sa propre taille calculée, tandis qu'un `rem` dans sa
`font-size` utilise la valeur initiale. Les `em`, pourcentages et `rem` de
`line-height` sont résolus une fois la taille de police finale connue ; un
facteur sans unité reste un facteur pour ses descendants. `letter-spacing` est
résolu de la même façon puis hérité comme une longueur absolue.

Les valeurs sont volontairement typées (`Display`, `Color`, `Edges`,
`FontWeight`) plutôt que conservées sous forme de chaînes. Cela prépare la
disposition et évite de reporter le parsing des valeurs à l'étage suivant.

### Texte (implémenté dans `nav-text`)

```rust
pub struct TextEngine { /* backend bitmap ou TrueType */ }
pub struct TextStyle { font_size: f32, line_height: f32, letter_spacing: f32, face: FontFace }
pub struct LineMetrics { ascent: f32, descent: f32, line_gap: f32 }
pub struct GlyphBitmap { width: usize, height: usize, left: i32, top: i32, coverage: Vec<u8> }
```

`TextEngine` est l'unique autorité pour l'avance d'un caractère, la largeur
d'une chaîne et les métriques verticales. `nav-layout` l'utilise pour le retour
à la ligne et `nav-paint` pour positionner les glyphes sur la ligne de base. Le
même `Arc<TextEngine>` est transporté jusqu'à la display list, ce qui interdit
une divergence entre mesure et peinture.

`line-height: normal` est résolu au layout à partir des métriques de la face
réellement mesurée. L'ascension et la descente sont arrondies séparément vers le
haut, comme FreeType, puis additionnées à l'interligne de la police ; la valeur
est stockée dans la boîte afin que la peinture réutilise exactement la même
hauteur de ligne. Le backend bitmap conserve son `1.2em` historique pour garder
les snapshots déterministes.

### Disposition (implémentée dans `nav-layout`)

```rust
pub struct LayoutTree {
    boxes: Vec<LayoutBox>,
    root: Option<BoxId>,
}

pub struct LayoutBox {
    node: Option<NodeId>,
    kind: BoxKind,
    // Partage le style unique calculé au lieu de le recopier.
    style: Arc<ComputedStyle>,
    content: Rect,
    padding: Edges,
    border: Edges,
    margin: Edges,
    children: Vec<BoxId>,
}
```

`BoxKind` distingue bloc, bloc anonyme, inline, texte, saut de ligne explicite,
conteneur flex et image remplacée. Les rectangles de contenu, de bordure et de
marge sont exposés par des accesseurs ; la disposition utilise des pixels
logiques en `f32`. Le facteur d'échelle sera appliqué au rendu. Un `LayoutBox`
fait 136 octets : son style est un `Arc<ComputedStyle>` partagé, stocké une
seule fois par valeur distincte dans le `StyleTree`. La disposition incrémentale
et les invalidations fines viendront après une première implémentation
correcte.

### Display list (implémentée dans `nav-paint`)

```rust
pub struct DisplayList {
    items: Vec<DisplayItem>,
}

pub enum DisplayItem {
    FillRect { rect: Rect, color: Color, radius: BorderRadius, clip: Option<Rect> },
    LinearGradient { rect: Rect, gradient: LinearGradient, radius: BorderRadius, clip: Option<Rect> },
    Text { x: f32, y: f32, text: String, color: Color, font_size: f32, line_height: f32, letter_spacing: f32, face: FontFace, clip: Option<Rect> },
    Image { rect: Rect, image: ImageData, radius: BorderRadius, clip: Option<Rect> },
    Outline { rect: Rect, radius: BorderRadius, width: f32, color: Color, clip: Option<Rect> },
}
```

La display list est une représentation concrète et immuable de ce qui doit être
dessiné. Elle permet des tests déterministes et sépare la disposition du backend
de rendu. Aucun trait générique de renderer n'est introduit avant l'existence
d'un second backend concret.

La display list porte aussi une référence au moteur de texte utilisé par la
disposition. Paint rasterise donc les glyphes avec exactement les mêmes
métriques et la même police que celles qui ont servi au retour à la ligne.

Le texte reste le point de couture à faire évoluer : `DisplayItem::Text` porte
encore une chaîne, une taille de police et une `FontFace`, et la rasterisation
est faite caractère par caractère. Une shaping complet (ligatures, bidi, scripts
complexes) nécessitera des runs de glyphes pré-positionnés, mais les métriques de
base sont désormais partagées.

## Règles de propriété et de partage

1. Un `Document` possède tous ses nœuds. Un `NodeId` n'est valide que pour le
   document qui l'a créé.
2. Chaque étage possède sa sortie et l'étage suivant l'emprunte immuablement.
3. Pas de `Rc<RefCell<...>>` dans le cœur du moteur.
4. Pas de références auto-référentes : les liens internes sont des IDs.
5. Pas d'état global mutable. Les ressources immuables partagées seront
   transmises via `Arc` à la périphérie.
6. Le moteur est mono-thread au départ. La parallélisation ne sera ajoutée
   qu'après mesure et sans `unsafe`.
7. `unsafe_code = "forbid"` dans tous les crates du workspace, sauf `nav-js`
   (compilateur JavaScript expérimental, hors du cœur du moteur) : `deny` dans
   la crate, et autorisé seulement dans `src/native.rs` pour exécuter le code
   machine généré par Cranelift.
8. Les chaînes de texte sont possédées par les nœuds dans un premier temps.
   Le partage de chaînes sera une optimisation mesurée, pas un choix par défaut.

## Gestion des erreurs

- Chaque crate expose ses erreurs explicites.
- Les erreurs implémentent `Display` et `std::error::Error::source`.
- Pas de `anyhow` dans les bibliothèques.
- `thiserror` ne sera ajouté que si la verbosité manuelle devient un problème
  réel.
- Les erreurs d'entrée/sortie sont fatales pour l'opération courante.
- Les erreurs de parsing HTML/CSS seront récupérables et collectées sous forme
  de diagnostics avec positions.
- Aucun `panic!` ne doit être déclenché par une entrée utilisateur.
- Les codes de sortie de la CLI sont : `0` succès, `1` erreur d'exécution,
  `2` erreur d'usage.

## Tests

Tests présents :

- chargement d'une source UTF-8 valide ;
- erreur sur fichier absent ;
- erreur sur contenu non UTF-8 ;
- création des nœuds document, doctype, élément, texte et commentaire ;
- liens parent/enfants/frères après ajout, insertion et détachement ;
- déplacement d'un nœud entre deux parents ;
- fusion de textes adjacents et ajout d'attributs manquants ;
- rejet des nœuds étrangers, du déplacement de la racine, de l'insertion avant
  la racine et des cycles ;
- parsing d'un document HTML complet et des éléments `html`/`head`/`body`
  implicites ;
- conservation des attributs, commentaires et espaces de noms ;
- fusion de texte produite par le parseur ;
- contenu de `<template>` stocké comme enfants ;
- collecte d'erreurs de parsing récupérables ;
- chargement et parsing d'une page via `nav-engine::Page` ;
- extraction des feuilles `<style>` et des attributs `style` ;
- sélecteurs de type, universel, id, classe, attribut, descendant et
  combinateurs `>`, `+` et `~` ;
- blocs `@media` filtrés par type, largeur de viewport et schéma de couleurs
  au moment de la cascade ;
- cascade par spécificité, ordre de source, `!important` et style inline ;
- styles par défaut du navigateur et héritage ;
- valeurs de couleurs, longueurs, marges et remplissages ;
- rejet des déclarations inconnues ou invalides ;
- métriques bitmap et TrueType de `nav-text`, y compris avances proportionnelles
  et masques de couverture ;
- mesure du texte par la disposition avec le moteur fourni et peinture avec le
  même moteur via la display list ;
- golden tests de l'arbre de disposition et de la display list, avec le backend
  bitmap pour des snapshots déterministes ;
- styles calculés exposés par `nav-engine::Page` ;
- affichage du résumé, de l'arbre DOM et des styles par la CLI ;
- scripts classiques exécutés avant la cascade, inline ou externes, modifiant
  le document que le moteur style et dispose (`nav-browser`) ;
- code de sortie et message en cas d'argument manquant ou excédentaire ;
- code de sortie et message en cas de fichier absent.

Les tests de source et de CLI utilisent `CARGO_TARGET_TMPDIR` et ne dépendent
d'aucune bibliothèque de fichiers temporaires. Les tests du DOM et du parseur
sont purement en mémoire.

Le corpus `tree-construction` d'`html5lib-tests` est vendorisé dans
`crates/nav-html/tests/data/tree-construction/` (snapshot `9329e64`, 57 fichiers
`.dat`, MIT ; le sous-dossier `scripted/`, qui dépend de l'exécution de
JavaScript, est exclu). Le harness
`crates/nav-html/tests/tree_construction.rs` compare les arbres produits
par l'adaptateur au format texte du corpus : 3165 cas passent, 192 cas
`#document-fragment` sont ignorés, sans échec. Un autre snapshot peut être testé
via `HTML5LIB_TREE_CONSTRUCTION_DIR`.

Tests prévus aux étapes suivantes :

- extension des sélecteurs (pseudo-classes, opérateurs d'attribut) ;
- tests de rendu headless ;
- tests de propriétés et fuzzing des parseurs ;
- tests de non-régression de performance, hors runners partagés.

## Benchmarks

Un harnais `divan` vit dans `crates/nav-engine/benches/engine.rs` et se lance
avec `cargo bench -p nav-engine`. Il mesure :

- le parsing HTML, la cascade et le chargement complet `Page::load` ;
- la largeur d'un paragraphe et la rasterisation d'un mot dans `nav-text` ;
- la disposition de la page de démonstration avec les backends bitmap et
  TrueType ;
- la construction de la display list ;
- le rendu logiciel 800x600 et le pipeline complet `Page::render`.

La CLI expose aussi `--timings` pour les phases chargement, layout et rendu. Le
détail des commandes, l'interprétation des mesures et les limites de `perf` sont
dans `docs/profiling.md`.

Les golden tests servent de garde-fou fonctionnel ; les benchmarks servent de
baseline indicative. Aucun seuil bloquant n'est imposé dans `check.sh`, les
runners partagés étant trop bruités. La stratégie reste : mesurer avant
d'optimiser, puis comparer avant/après sur la même machine.

### Backlog d'optimisations mesurées

Sur la démo 800x600, le rendu logiciel pèse plus de 95 % du temps de frame
(~1,47 ms contre ~17 µs de disposition et ~0,4 µs de display list). La
génération des masques de glyphes représente environ 5 % (~77 µs pour ~220
caractères visibles). Le reste est du mélange pixel par pixel dans le
rasteriseur. Ces mesures interdisent d'optimiser au hasard : les postes
suivants restent volontairement dans le backlog jusqu'à ce qu'un déclencheur
les rende utiles.

Sur une page extrême (`examples/chatprime.html`, ~1,2 Mo de HTML et ~2,9 Mo de
CSS), `Page::load` et `StyleTree::compute` portent l'essentiel du pic. Les
propriétés personnalisées y sont stockées en deltas chaînés : une surcharge
ajoute une petite couche locale et partage la table héritée au lieu de la
recopier. Le pic reste ainsi autour de ~89 Mo. `:is()` et `:where()` étant
désormais évalués, la page rend son vrai thème sombre et le temps de chargement
(~3,9 s) est dominé par le matching des sélecteurs et la cascade ; le parsing
HTML et le parsing CSS restent faibles en comparaison.

| Optimisation | Gain attendu aujourd'hui | Coût / risque | Déclencheur |
|---|---|---|---|
| Cache ou atlas de glyphes | ~5 % au mieux (masques de glyphes), moins après surcoût de cache | cache par `(char, taille)`, gestion mémoire, propriété partagée | atlas nécessaire à `wgpu`, pages très riches en texte, ou texte devenu dominant |
| Rasterisation par spans au lieu de rectangles 1×1 | potentiellement fort, à mesurer | réécriture locale de `fill_rect`/blend | si le backend logiciel reste principal et que le viewer doit être plus fluide |
| Repaint partiel au scroll | fort sur le défilement | invalidation de zones, copie de framebuffer | si le scroll devient perceptiblement saccadé |
| Cache de layout et de display list | ~1-2 % ici | invalidation fine, dépendances entre étages | pages dynamiques, interaction, ou layout qui dépasse le rendu |
| Runs de glyphes pré-positionnés | prépare shaping/bidi et l'atlas | change le contrat de `DisplayItem::Text` | arrivée du shaping ou du backend GPU |
| Benchmarks parsing/styles | inconnu | harnais supplémentaire | si `Page::load` devient un chemin chaud |

Règle : une ligne du backlog ne sort que si un benchmark ou une gêne
utilisateur la justifie ; on remesure avant et après. Les choix structurels
déjà faits (moteur de texte partagé, display list qui transporte ce moteur)
sont conservés, car ils évitent une divergence layout/paint sans imposer de
cache prématuré.

## Outillage et vérification locale

- toolchain stable décrite dans `rust-toolchain.toml` ;
- `rustfmt.toml` avec l'édition 2024 ;
- lints workspace : `unsafe_code = "forbid"`, Clippy `all` en avertissement ;
  `nav-js` a sa propre table, identique avec `unsafe_code = "deny"` et
  `clippy::undocumented_unsafe_blocks` ;
- script `scripts/check.sh` : formatage, Clippy avec `-D warnings`, tests et
  build release sur Linux ;
- `cargo bench -p nav-engine` pour la baseline de performance ;
- `UPDATE_GOLDEN=1 cargo test -p nav-layout --test golden` et
  `UPDATE_GOLDEN=1 cargo test -p nav-paint --test golden` pour régénérer les
  snapshots, avec revue du diff avant commit.

Aucune CI distante n'est configurée. Le script est portable et pourra être
réutilisé par n'importe quelle forge, un runner auto-hébergé ou un hook local.
Une matrice Windows/macOS/Android/iOS sera ajoutée lorsque les premières
briques multiplateformes existeront réellement.

Le code original de Nav est sous MPL-2.0. Les obligations de cette licence et
celles des dépendances actuelles et futures sont documentées dans
[`docs/licences.md`](licences.md).

## Risques et mitigations

| Risque | Mitigation |
|---|---|
| Complexité du HTML5 | Utiliser `html5ever` plutôt que réécrire un parseur |
| Verrouillage prématuré du DOM | Arène à IDs, crate `nav-dom` isolé, réévaluation avant JavaScript |
| Complexité du CSS | Sous-ensemble progressif, séparation syntaxe / sélecteurs / cascade |
| Shaping du texte | `nav-text` centralise mesure et rasterisation ; shaping/bidi à ajouter derrière la même interface |
| API et drivers GPU | Différer `wgpu`, limiter les features, prévoir des tests headless |
| Obligations MPL | Conserver les notices, publier les fichiers modifiés, auditer les dépendances |
| Optimisations prématurées | Mesurer avant d'optimiser, garder les structures simples |
| Portabilité prématurée | Linux d'abord, pas d'abstraction de plateforme avant un second OS |
| Encodages HTML non UTF-8 | Limitation documentée, détection d'encodage avant le parseur |
| Templates non conformes | Contenu stocké comme enfants du template ; fragment dédié à introduire |
| Sérialisation SVG/XML | Les espaces de noms des éléments et attributs sont conservés ; préfixes et sérialisation à compléter |

## Alternatives écartées

| Sujet | Alternative | Raison de l'écart |
|---|---|---|
| Organisation | Un seul crate avec `lib.rs` et `main.rs` | La séparation moteur/CLI est un besoin immédiat et prépare le découpage futur |
| DOM | `Rc<RefCell<Node>>` | Coût mémoire, borrow panics, mauvaise localité |
| DOM | `typed-arena` avec références | Complexité des lifetimes et des structures auto-référentes |
| Nœuds | `trait Node` + `Box<dyn Node>` | Dispatch dynamique et allocations sans besoin ; les éléments sont des données |
| HTML | Parseur maison | Coût de compatibilité trop élevé par rapport à `html5ever` |
| CSS | `lightningcss` ou Stylo complet | Trop lourd ou trop orienté outillage pour le périmètre initial |
| Rendu | `wgpu` immédiatement | Inutile sans disposition ; difficile à tester et à itérer |
| Erreurs | `anyhow` partout | Perte de typage et de contexte dans les bibliothèques |
| Threads | Parallélisation précoce | Pas de mesure, complexité prématurée |

## Prochaines étapes recommandées

1. Poursuivre la robustesse du flux inline : fonds inline répétés par ligne,
   shaping/bidi dans `nav-text`.
2. Poursuivre les petits incréments CSS/layout/paint au besoin
   (`background-image`, etc.).
3. Ajouter des golden tests de disposition/display list et des benchmarks
   avant d'attaquer l'incrémental.
4. Étudier `wgpu` dans un spike isolé.
5. Interaction et réseau : faits (navigation, liens, historique, formulaires
   `GET` et `POST`). Suivants naturels : dessin des contrôles, cookies, onglets,
   cache HTTP, puis invalidation fine pour éviter de recalculer toute la page.

## Non-objectifs actuels

- JavaScript complet : le support expérimental est limité aux scripts classiques,
  sans modules, `document.write`, `defer`/`async`, ni invalidation fine ;
- moteur CSS complet ;
- rendu GPU ;
- dessin des contrôles, envoi de fichiers, cookies, cache HTTP et HTTP/2 ;
- abstractions de plateforme ;
- optimisation prématurée de la mémoire ou du CPU ;
- compatibilité avec l'ensemble du Web.
