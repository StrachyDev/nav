# Prochaines étapes

Document de reprise pour continuer le projet sur une autre machine.

> État fonctionnel détaillé (ce qui est déjà fait) : voir [`docs/acquis.md`](acquis.md).
> Priorités opérationnelles courantes (compat HTML/CSS Wikipedia) : voir [`docs/to-do-now.md`](to-do-now.md).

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

### 3. Étendre CSS/layout (petits incréments)

Objectif : couvrir les cas nécessaires pour des pages de test simples.

Candidats prioritaires :
- `@container` size queries, utile notamment pour Tailwind v4.


Règle : chaque ajout = parsing + cascade + layout/paint + tests ciblés.

### 8. Étape suivante “grosse”

- Pour le cas concret shaped, vérifier visuellement les points d'accroche dans
  le viewer à 360 px et 1280 px et contrôler le rendu des faces bold/oblique ;
  ajouter ensuite les propriétés manquantes (`font-family`, `user-select`)
  selon l'écart visuel mesuré.
- Spike `wgpu` isolé pour présenter le framebuffer / primitives 2D (sans coupler au moteur trop tôt).
- Continuer selon `docs/architecture.md` (display list plus riche, puis backend fenêtre/GPU).

## Limites connues

- Noto Sans et Noto Sans Mono embarquées (quatre faces chacune), plus les familles nommées chargées par `@font-face` ; les listes `font-family` sont essayées dans l'ordre avant le repli générique, mais sans `local()`, `format()`/`unicode-range` réels ni plages de weight/style (correspondance simple sur quatre faces) et sans chaîne de repli système. Le backend bitmap 5x7 ne couvre que l'ASCII et sert de repli déterministe.
- Pas de shaping, bidi, ligatures ni scripts complexes ; les avances sont calculées caractère par caractère avec le crénage simple fourni par la police.
- `line-height` positionne les glyphes avec un demi-interligne ; `normal` utilise les métriques de la police embarquée (le backend bitmap garde `font-size * 1.2`).
- Clipping du viewport et `overflow: hidden` ; défilement horizontal par conteneur disponible dans le viewer avec un geste horizontal ou Maj + molette, capture d'un offset dans la CLI ; snap horizontal limité aux enfants directs et alignements start/center/end ; barres de défilement superposées avec pouce déplaçable et clic sur la piste, sans glisser natif du contenu.
- Fonds des boîtes inline non répétés par ligne quand elles se poursuivent sur plusieurs lignes.
- Effondrement des marges verticales limité aux frères adjacents, aux blocs
  vides et au premier/dernier enfant d'un parent ; il ne traverse pas encore un
  premier/dernier enfant vide reliant plusieurs groupes ; les floats sont limités
  au placement gauche/droite, à l’exclusion des lignes inline et à `clear`, sans
  formes ni gestion complète des contextes de formatage. Positionnement limité : les boîtes
  absolues se résolvent contre l'ancêtre positionné le plus proche, les boîtes
  fixes contre le viewport, les décalages de `relative` sont appliqués après la
  disposition et les largeurs automatiques utilisent une approximation
  shrink-to-fit ; `z-index` est simplifié (ordre d'empilement entre enfants
  directs seulement) et `position: sticky` ne gère que l'axe vertical, sans
  conteneurs de défilement imbriqués.
- Flexbox : sous-ensemble volontairement partiel (pas d'`align-content` ni
  d'alignement sur la ligne de base) ; `flex-basis` et le raccourci `flex`
  fixent la taille de base, `flex-grow` distribue l'espace libre, `flex-shrink`
  réduit les items qui débordent sans prise en compte des tailles min-content,
  `gap` ajoute un espacement fixe en pixels, `align-self` surcharge
  `align-items` par item et `order` modifie l'ordre de disposition.
- Grid : sous-ensemble minimal (pas de noms de lignes, `auto-fit` ne replie pas
  les pistes vides, le nombre de répétitions ne tient pas compte des pistes
  voisines, zones non rectangulaires ignorées, `grid-auto-flow` limité au flux
  en ligne (`row`, `dense`), sans mode `column`) ;
  `justify-items`/`justify-self` alignent horizontalement les items à largeur
  définie ou au contenu dans leur cellule, `justify-content` répartit l'espace
  libre entre les colonnes fixes, les pistes `auto` des colonnes sont
  traitées comme une part d'espace libre et les items à hauteur automatique
  sont étirés sans repositionner leur contenu interne.
- `text-align` ne déplace pas encore une boîte `inline-block` comme un tout ;
  son contenu interne est exclu de la mesure de ligne et reste à sa place.
- `srcset` n'est utilisé que comme repli quand `src` est absent (premier candidat). Les images de fond `url()` sont prises en charge (première couche seulement,
avec `background-size`/`position`/`repeat`) ; pas de dégradés radiaux ou répétés, ni de SVG. `object-fit`/`object-position` et `aspect-ratio` (éléments remplacés et blocs à hauteur automatique) sont implémentés de façon simplifiée. Les images JPEG/PNG/GIF/WebP/ICO, locales, distantes ou `data:`, sont décodées ; les feuilles `<link rel="stylesheet">` et les images distantes sont chargées par `PageLoader`, tandis qu'`@import` reste ignoré. Les `@media` se limitent aux types `screen`/`all`, aux conditions `min-width`/`max-width` en pixels et à `prefers-color-scheme: dark | light` ; la cascade est réévaluée à la largeur réelle du viewport et au schéma choisi (`--dark` en CLI, touche `T` dans le viewer), mais seulement sur ces conditions (`min-height`/`max-height` ne participent pas encore). `::before`/`::after` génèrent une boîte texte pour les chaînes et fonctions de `content`, ou une boîte image pour un `url()` résolu (`none`/`normal` ou absent = pas de boîte) ; un seul `url()` par pseudo-élément est peint et les compteurs déclarés sur le pseudo-élément lui-même sont ignorés. Styles de bordure limités à `solid`/`dashed`/`dotted` (segments proportionnels à l'épaisseur) ; `box-shadow` est peint par distance signée à la boîte arrondie, flou inclus ; les fonctions mathématiques ne gèrent pas les unités autres que `px`, pourcentage et `rem` ; pourcentages limités à `width`, `min-width`, `max-width`, `font-size`, `line-height` et `calc()` des propriétés dimensionnées (une hauteur en pourcentage sur une image remplacée retombe sur le ratio intrinsèque).
- Viewer : rendu logiciel via `softbuffer` (pas `wgpu`).
- Parsing limité aux documents complets : les cas `#document-fragment` du corpus html5lib-tests sont ignorés.

## Commandes utiles

```sh
./scripts/check.sh
cargo test --workspace
cargo bench -p nav-engine
cargo test -p nav-html --test tree_construction -- --nocapture

# Régénérer les snapshots golden (relire le diff avant commit) :
UPDATE_GOLDEN=1 cargo test -p nav-layout --test golden
UPDATE_GOLDEN=1 cargo test -p nav-paint --test golden

# Corpus alternatif (snapshot externe) :
HTML5LIB_TREE_CONSTRUCTION_DIR=/chemin/vers/tree-construction \
  cargo test -p nav-html --test tree_construction tree_construction_external_corpus -- --nocapture

cargo run -p nav-cli -- examples/demo.html
cargo run -p nav-cli -- examples/demo.html --out /tmp/demo.ppm
cargo run -p nav-viewer -- examples/demo.html

# Stress test optionnel avec une grosse page locale (fichiers non versionnés) :
cargo run -p nav-cli -- examples/youtube.html --out /tmp/youtube.ppm
```
