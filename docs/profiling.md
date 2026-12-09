# Profiling du moteur

Ce document décrit comment mesurer le pipeline headless sans confondre une
impression visuelle avec un coût réel. Les optimisations doivent partir d'une
mesure reproductible et d'une fixture connue.

## Principes

- Mesurer d'abord le chemin complet, puis isoler l'étage suspect.
- Comparer les médianes, pas le meilleur échantillon.
- Garder `examples/demo.html` comme fixture stable pour les benchmarks ; utiliser
  `examples/flex.html` et `examples/youtube.html` pour les smoke tests de rendu.
- Ne pas optimiser une fonction dont le coût est négligeable devant le rendu.
- Vérifier chaque changement avec `./scripts/check.sh`.

## Commandes rapides

| Besoin | Commande |
| --- | --- |
| Tous les benchmarks | `cargo bench -p nav-engine` |
| Un benchmark précis | `cargo bench -p nav-engine -- page_load` |
| Phases de la CLI | `cargo run -p nav-cli --release -- examples/demo.html --out /tmp/demo.ppm --timings` |
| Audit d'un viewport | `cargo run -p nav-cli --release -- examples/shaped.html --width 360 --height 800 --out /tmp/shaped-360.ppm` |
| Capture d'une zone défilante | ajouter `--scroll-x .scroll_x=400` |
| Temps mural et mémoire | `/usr/bin/time -v target/release/nav examples/youtube.html --out /tmp/youtube.ppm` |
| Compteurs CPU | `perf stat -d target/release/nav examples/demo.html > /dev/null` |
| Profil d'appels | `perf record -g target/release/nav examples/demo.html > /dev/null` puis `perf report` |
| Flamegraph | `cargo flamegraph -p nav-cli -- examples/demo.html` |

`perf record` peut échouer avec
`Access to performance monitoring and observability operations is limited`
quand `kernel.perf_event_paranoid` vaut `2`. Utiliser temporairement
`sudo sysctl kernel.perf_event_paranoid=1`, ou lancer l'outil avec les
capabilities `CAP_PERFMON`/`CAP_SYS_ADMIN`. `perf stat` reste souvent utilisable
sans ce réglage.

Le viewer réutilise le `LayoutTree` courant pour repérer la zone sous le
pointeur pendant le défilement horizontal. Le snap `mandatory` avance vers le
point suivant dans le sens du geste, y compris pour les petites impulsions de
molette ; cela évite le retour immédiat au point le plus proche.

## Étage par étage

### 1. Chargement et parsing HTML

- `parse_html` : `nav_html::parse` sur la fixture `demo.html`.
- `page_load` : lecture du fichier, parsing, feuilles de style, cascade,
  décodage des images et création du moteur de texte.
- `page_load` est volontairement mesuré à part : il inclut les entrées/sorties et
  la préparation du moteur de texte, pas seulement le parseur.

Si `page_load` domine alors que `parse_html` est rapide, chercher du côté des
feuilles de style, du décodage d'images ou de l'initialisation de la police.

### 2. CSS et cascade

- `style_compute` : `StyleTree::compute` sur le document déjà parsé.
- Les coûts typiques sont le matching des sélecteurs et la résolution des
  propriétés personnalisées. Une page avec beaucoup de règles peut être profilée
  avec `perf record` pour voir la part du matching et celle des valeurs.

### 3. Disposition

- `layout_bitmap` : backend de texte déterministe, utile pour comparer les
  changements de layout sans le coût de la police TrueType.
- `layout_embedded` : police DejaVu Sans embarquée, plus représentatif du rendu
  réel.
- Mesurer les deux : une régression qui n'apparaît qu'avec la police pointe vers
  la mesure du texte, pas vers l'empilement des boîtes.

### 4. Display list

- `display_list` : construction de la liste de peinture depuis un layout déjà
  calculé.
- Cet étage doit rester très en dessous du rendu ; sinon, vérifier le nombre de
  rectangles, de textes et d'images produits.

### 5. Rendu

- `render_800x600` : rastérisation d'une display list existante.
- `page_render_800x600` : layout, display list et rastérisation pour une page
  complète.
- La différence entre les deux donne le coût du layout et de la construction de
  la display list dans le chemin de rendu.

### 6. Bout en bout

La CLI avec `--timings` affiche trois durées :

```text
timings: load 28.500 ms, layout 0.040 ms, render 2.100 ms
```

- `load` correspond à `Page::load` ;
- `layout` correspond au layout affiché par la CLI ;
- `render` correspond à la peinture du layout déjà calculé
  (`render_layout_with_scroll_offsets`) : la CLI et le viewer ne reconstruisent
  plus un second layout avant de peindre. `Page::render` reste disponible pour
  les appels autonomes et refait alors un layout complet.

Pour une mesure système complète, préférer `/usr/bin/time -v` et `perf stat` à
une mesure interne, car ils incluent le démarrage du processus et les appels
système.

La CLI accepte `--width` et `--height` pour construire les styles et le layout
au viewport choisi. `--scroll-x selector=pixels` applique un offset horizontal
à une zone identifiée par balise, `#id` ou `.classe`, borné à sa plage valide.
Le fond de canvas est calculé avec les styles du même viewport que le layout.
Exemple pour les deux slides de `shaped.html` :

```sh
cargo run -p nav-cli --release -- examples/shaped.html --width 360 --height 800 \
  --scroll-x .scroll_x=400 --out /tmp/shaped-second-slide.ppm --timings
```

## Lecture d'une baseline

Exemple de sortie locale avec `cargo bench -p nav-engine` (médianes, fixture
`examples/demo.html`) :

| Benchmark | Médiane |
| --- | --- |
| `parse_html` | ~47 µs |
| `style_compute` | ~16 µs |
| `layout_bitmap` | ~17 µs |
| `layout_embedded` | ~24 µs |
| `display_list` | ~0,53 µs |
| `render_800x600` | ~1,9 ms |
| `page_render_800x600` | ~1,8 ms |
| `page_load` | ~0,10 ms |
| `text_width` | ~3,3 µs |
| `rasterize_word` | ~4,8 µs |

Ces valeurs dépendent de la machine et de la version des dépendances. Elles
servent à repérer un ordre de grandeur et une régression, pas à établir un
classement absolu.

Enseignement actuel : avant mise en cache, `page_load` était dominé par
l'initialisation du moteur de texte (parsing de la police embarquée, environ
28,5 ms par page). La police est maintenant parsée une seule fois par processus
et partagée via `Arc`, ce qui ramène `page_load` autour de 0,10 ms sur cette
fixture. Le benchmark chauffe ce cache : un processus neuf paie encore une fois
l'initialisation de la police, soit environ 80 ms en release sur la machine de
développement. Le parseur HTML, la cascade et le layout restent très en dessous
de la milliseconde. Le rendu logiciel 800x600 reste l'étage le plus coûteux du
chemin d'affichage après le chargement.

Sur `examples/youtube.html`, la CLI release mesure typiquement un chargement de
plusieurs centaines de millisecondes (parsing HTML et CSS volumineux, décodage
des images), un layout de quelques dizaines de millisecondes et un rendu d'une
vingtaine de millisecondes quand il réutilise le layout. Ces chiffres incluent
le premier chargement de police dans `load`.

## Page extrême et mémoire

`examples/chatprime.html` sert de smoke test extrême : environ 1,2 Mo de HTML,
23 feuilles CSS pour ~2,9 Mo, 13 559 éléments stylés et ~18 000 boîtes de
layout. Une sonde par étape montre que le pic est atteint dans `Page::load` et,
plus précisément, dans `StyleTree::compute` : lecture de la source ~4 Mo,
parsing HTML ~10 Mo, parsing CSS ~30 Mo, puis calcul des styles.

Le CSS de cette page s'appuie massivement sur `:is()` et `:where()`. Tant que
ces pseudo-classes n'étaient pas évaluées, leurs règles ne matchaient jamais :
la page restait claire et une grande partie du travail de cascade était
évitée. Elles sont maintenant prises en charge, ce qui applique le vrai thème
sombre et augmente le nombre de déclarations retenues par élément.

Les propriétés personnalisées sont stockées en deltas chaînés : chaque style
partage le parent et n'ajoute qu'une petite couche locale. Une première version
recopiait la table héritée entière dès qu'un élément surchargeait une seule
variable (`Arc::make_mut` aplatissait le delta). Avec des milliers de variables
`--tw-*` héritées, cela faisait gonfler `StyleTree::compute` jusqu'à ~400 Mo.
La surcharge crée désormais une nouvelle couche au lieu de copier la table
parente, ce qui ramène le pic autour de ~90 Mo. Le rendu réutilise par ailleurs
le layout déjà calculé.

Mesures release sur la machine de développement, CLI avec layout réutilisé :

| Page | `load` | `layout` | `render` | Pic RSS | Mur |
| --- | --- | --- | --- | --- | --- |
| `examples/chatprime.html` | ~3,9 s | ~0,41 s | ~0,06 s | ~89 Mo | ~4,5 s |
| `examples/youtube.html` | ~0,56 s | ~0,04 s | ~0,02 s | ~95 Mo | ~0,70 s |

Le temps de `load` de la page extrême est aujourd'hui dominé par le matching
des sélecteurs et la cascade sur 23 feuilles CSS. La mémoire, elle, n'est plus
le facteur limitant.

Pour refaire l'analyse, isoler les étapes de `Page::load` avec une sonde locale
(lecture de la source, parsing HTML, parsing CSS, `StyleTree::compute`,
initialisation du texte) et relever le RSS après chacune. La sonde elle-même
n'est pas commitée : elle dépend de `/proc/self/statm` et ne fait pas partie du
chemin de production.

## Outils mémoire

`/usr/bin/time -v` fournit le pic de RSS sans dépendance supplémentaire. Pour une
analyse plus fine, `valgrind --tool=massif`, `heaptrack` ou `samply` peuvent être
utilisés s'ils sont installés ; ils ne font pas partie des prérequis du projet.
