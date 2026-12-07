# Prochaines étapes

Document de reprise pour continuer le projet sur une autre machine.

## État actuel (branche `main`, poussée)

Derniers commits :
- `9167870` Support hidden elements and fix block-in-inline layout
- `c0f5213` Update handoff notes for inline layout work
- `76505d3` Make inline layout handle whitespace, wrapping and line breaks
- `d001472` Validate HTML parser against html5lib tree-construction corpus
- `c07e650` Add html5lib tree-construction test harness
- `f5fb122` Add basic scroll support in viewer rendering
- `cbdd04f` Add smoke tree-construction tests for html parser
- `53aa087` Wrap inline text within layout width
- `cf31dc5` Support basic width and height in layout

Fonctionnel :
- Chargement HTML local UTF-8 (`nav-engine` / `Page::load`).
- DOM en arène (`nav-dom`).
- Parsing HTML5 via `html5ever` (`nav-html`), validé sur le corpus `tree-construction` d’`html5lib-tests` (3165 cas, 192 fragments ignorés, 0 échec).
- CSS minimal (`nav-css`) : sélecteurs type/universel/id/classe/attribut/descendant, cascade, `!important`, `style` inline, UA stylesheet (dont `[hidden]`), `display/color/background-color/font-size/font-weight/width/height/margin/padding/border/overflow`, couleurs `rgb()`/`rgba()`.
- Layout minimal (`nav-layout`) : bloc/inline/texte, blocs anonymes, marges/padding/bordures, `width` px/`%`/auto, `height` px/auto, effondrement des espaces, wrapping texte et `<br>`, blocs insérés dans un contexte inline replacés sur leur propre ligne.
- Rendu headless (`nav-paint`) : display list, fonds, texte bitmap 5x7 ASCII, export PPM.
- CLI (`nav-cli`) : dump DOM/styles/layout + `--out rendu.ppm`.
- Viewer (`nav-viewer`, `winit` + `softbuffer`) : affichage logiciel + scroll vertical.
- Page de démo : `examples/demo.html`.

Validation habituelle : `./scripts/check.sh` (fmt, clippy `-D warnings`, tests, build release).

## Démarrage sur l’autre machine

```sh
git pull
./scripts/check.sh
```

Smoke tests manuels :

```sh
cargo run -p nav-cli -- examples/demo.html --out /tmp/demo.ppm
cargo run -p nav-viewer -- examples/demo.html
```

## Priorités recommandées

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
- option `ParseOptions::scripting_enabled` (Nav n’exécute pas JavaScript) ;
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
`white-space`, largeur des glyphes réelle.

### 3. Étendre CSS/layout (petits incréments)

Objectif : couvrir les cas nécessaires pour des pages de test simples.

Candidats prioritaires :
- `white-space` et `vertical-align` simples.

Fait :
- couleurs `rgb()`/`rgba()` (syntaxe virgule et moderne, canaux numériques ou
  en pourcentage, alpha) ;
- pourcentages pour `width`, résolus contre la largeur du bloc conteneur puis
  bornés à l'espace disponible ;
- bordures `solid` simples (`border`, `border-width`, `border-style`,
  `border-color`), prises en compte dans les boîtes de layout et peintes par
  `nav-paint` ;
- `overflow: hidden` : clip des descendants et du contenu à la padding box,
  appliqué dans la display list puis au raster ;
- `text-align: left/center/right` : alignement des lignes inline dans un bloc,
  hérité et appliqué au layout ;
- `box-sizing: content-box | border-box` : `width` désigne la content box ou la
  border box, les largeurs restant bornées à l'espace disponible.

Règle : chaque ajout = parsing + cascade + layout/paint + tests ciblés.

### 4. Viewer / UX de debug

Objectif : rendre les itérations visuelles plus rapides.

À faire :
- Afficher le titre/chemin dans la fenêtre (déjà titre “Nav”, possible d’ajouter le nom du fichier).
- Ajouter zoom simple ou taille de viewport configurable (option CLI/env).
- Ajouter mode “reload” manuel (touche `R`) en rechargeant le fichier depuis disque.
- Gérer erreurs de rendu de façon non bloquante (garder la dernière frame si reload échoue, log stderr).

### 5. Texte réel (avant GPU)

Objectif : remplacer la police bitmap 5x7 par une mesure/rendu de police réaliste.

À faire (spike puis intégration) :
- Évaluer une crate de font/raster texte (`fontdue`, `ab_glyph` + `ttf-parser`, ou autre) selon licence/simplicité.
- Introduire une abstraction de mesure de texte utilisée par layout et paint (même source de vérité).
- Conserver un backend bitmap de fallback pour tests simples si utile.

Critère de sortie : rendu texte lisible avec police TrueType, métriques cohérentes layout/paint.

### 6. Étape suivante “grosse” (après 1-5)

- Spike `wgpu` isolé pour présenter le framebuffer / primitives 2D (sans coupler au moteur trop tôt).
- Continuer selon `docs/architecture.md` (display list plus riche, puis backend fenêtre/GPU).

## Limites connues

- Texte bitmap 5x7 ASCII uniquement (pas d’UTF-8 glyphes réels, pas de shaping/bidi/ligatures).
- Mesure texte heuristique (`font_size * 0.6`) ; wrapping basique mais espaces effondrés.
- Clipping du viewport et `overflow: hidden` ; pas de barres de défilement (`scroll`/`auto` traités comme `hidden`).
- Fonds des boîtes inline non répétés par ligne quand elles se poursuivent sur plusieurs lignes.
- Pas de margin collapsing, floats, flex, grid, positionnement.
- Pas d’images, media queries, ni de feuilles externes ; styles de bordure limités à `solid` ; pourcentages limités à `width`.
- Viewer : rendu logiciel via `softbuffer` (pas `wgpu`).
- Parsing limité aux documents complets : les cas `#document-fragment` du corpus html5lib-tests sont ignorés.

## Commandes utiles

```sh
./scripts/check.sh
cargo test --workspace
cargo test -p nav-html --test tree_construction -- --nocapture

# Corpus alternatif (snapshot externe) :
HTML5LIB_TREE_CONSTRUCTION_DIR=/chemin/vers/tree-construction \
  cargo test -p nav-html --test tree_construction tree_construction_external_corpus -- --nocapture

cargo run -p nav-cli -- examples/demo.html
cargo run -p nav-cli -- examples/demo.html --out /tmp/demo.ppm
cargo run -p nav-viewer -- examples/demo.html

# Stress test optionnel avec une grosse page locale (fichiers non versionnés) :
cargo run -p nav-cli -- examples/youtube.html --out /tmp/youtube.ppm
```
