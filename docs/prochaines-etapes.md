# Prochaines étapes

Document de reprise pour continuer le projet sur une autre machine.

## État actuel (branche `main`, poussée)

Derniers commits :
- `c07e650` Add html5lib tree-construction test harness
- `f5fb122` Add basic scroll support in viewer rendering
- `cbdd04f` Add smoke tree-construction tests for html parser
- `53aa087` Wrap inline text within layout width
- `cf31dc5` Support basic width and height in layout
- `dee26d9` Add minimal windowed page viewer
- `7a31db6` Add minimal layout and headless rendering pipeline

Fonctionnel :
- Chargement HTML local UTF-8 (`nav-engine` / `Page::load`).
- DOM en arène (`nav-dom`).
- Parsing HTML5 via `html5ever` (`nav-html`).
- CSS minimal (`nav-css`) : sélecteurs type/universel/id/classe/descendant, cascade, `!important`, `style` inline, UA stylesheet, `display/color/background-color/font-size/font-weight/width/height/margin/padding`.
- Layout minimal (`nav-layout`) : bloc/inline/texte, blocs anonymes, marges/padding, `width`/`height` px/auto, wrapping texte basique.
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

### 1. Valider le parseur HTML avec un corpus tree-construction (priorité du plan)

Objectif : sécuriser l’adaptateur `html5ever -> nav-dom` au-delà des smoke tests.

Déjà en place :
- Harness : `crates/nav-html/tests/tree_construction.rs`
- Fixture vendored smoke : `crates/nav-html/tests/data/tree-construction/smoke.dat`
- Test externe optionnel : variable d’environnement `HTML5LIB_TREE_CONSTRUCTION_DIR`.

À faire :
- Obtenir un corpus `tree-construction` `.dat` compatible html5lib-tests (dossier contenant les fichiers `.dat`).
- Lancer :

```sh
HTML5LIB_TREE_CONSTRUCTION_DIR=/chemin/vers/tree-construction \
  cargo test -p nav-html --test tree_construction -- --nocapture
```

- Commencer par un sous-ensemble (ou exécuter tout le corpus) puis corriger les écarts.
- Étendre le harness si nécessaire (mais garder le comportement actuel) :
  - prise en charge/skip explicite des cas non supportés (`#document-fragment`, `script-on`, etc. sont déjà partiellement gérés) ;
  - rapporter les divergences de façon lisible.

Points d’attention :
- Le clone rapide de `https://github.com/html5lib/html5lib-tests` testé sur cette machine ne contenait pas `tree-construction/*.dat` dans l’état récupéré ; vérifier la source/branche/snapshot du corpus avant d’investir dans des corrections.
- Les divergences probables : templates, namespaces/attributs, quirks, adoption agency / cas de récupération, attributs dupliqués/ordre.
- Critère de sortie : corpus/snapshot retenu exécuté en CI locale (`scripts/check.sh` ou commande documentée), avec écarts connus documentés.

### 2. Rendre le texte/layout inline plus robuste

Objectif : réduire les débordements visuels restants et rendre le flux texte plus prévisible.

À faire :
- Ajouter un clipping simple au rendu (au minimum clip au viewport ; idéalement clip à la border box/content box des blocs).
- Améliorer le wrapping/espaces :
  - normalisation des espaces blancs (collapsing) ;
  - gestion des retours ligne/espaces multiples selon un sous-ensemble CSS simple ;
  - éviter les espaces “perdus” ou artefacts de mesure.
- Améliorer le modèle inline (MVP) :
  - padding/margin inline simples ;
  - meilleure hauteur de ligne ;
  - gestion plus propre des boîtes inline imbriquées.

Critère de sortie : `examples/demo.html` rendu sans débordement visible inattendu ; tests de layout ajoutés.

### 3. Étendre CSS/layout (petits incréments)

Objectif : couvrir les cas nécessaires pour des pages de test simples.

Candidats prioritaires :
- `box-sizing` (ou documenter clairement le modèle actuel content-box).
- `border` simple (couleur/épaisseur/style solid minimal) en layout + paint.
- `overflow: hidden` (au moins pour le clipping).
- `text-align: left/center/right` simple.
- Pourcentages simples pour `width` (si nécessaire).
- Couleurs `rgb()`/`rgba()`.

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
- Mesure texte heuristique (`font_size * 0.6`) ; wrapping basique.
- Pas de clipping/`overflow` ; le contenu peut dépasser visuellement.
- Pas de margin collapsing, floats, flex, grid, positionnement.
- Pas d’images, bordures, `rgba()` CSS parser, pourcentages, media queries.
- Viewer : rendu logiciel via `softbuffer` (pas `wgpu`).
- Corpus html5lib-tests tree-construction externe non validé sur cette machine (source/snapshot à confirmer).

## Commandes utiles

```sh
./scripts/check.sh
cargo test --workspace
cargo test -p nav-html --test tree_construction -- --nocapture

cargo run -p nav-cli -- examples/demo.html
cargo run -p nav-cli -- examples/demo.html --out /tmp/demo.ppm
cargo run -p nav-viewer -- examples/demo.html
```
