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
| Profil plat | `perf record -e cycles:u -F 999 -o /tmp/nav.data -- target/release/nav examples/demo.html > /dev/null` puis `perf report -i /tmp/nav.data --stdio --no-children --sort=symbol` |
| Profil avec piles d'appels | `perf record -e cycles:u -g --user-callchains target/release/nav examples/demo.html > /dev/null` |
| Flamegraph | `cargo flamegraph -p nav-cli -- examples/demo.html` |

Avec `kernel.perf_event_paranoid=2`, `perf record` sans filtre tente de profiler
le noyau et échoue avec
`Access to performance monitoring and observability operations is limited`.
Restreindre l'échantillonnage à l'espace utilisateur fonctionne sans réglage :
`-e cycles:u` pour un profil plat, et `-g --user-callchains` pour les piles
d'appels. Sinon, utiliser temporairement
`sudo sysctl kernel.perf_event_paranoid=1`, ou lancer l'outil avec les
capabilities `CAP_PERFMON`/`CAP_SYS_ADMIN`. `perf stat` reste utilisable sans
réglage.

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
- `layout_embedded` : police Noto Sans embarquée, plus représentatif du rendu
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
timings: load 68.000 ms, layout 0.100 ms, render 3.400 ms
```

- `load` correspond à `Page::load` ;
- `layout` correspond au layout affiché par la CLI. Au viewport par défaut de
  800 px, la CLI réutilise les styles déjà calculés par `Page` et ne paie que la
  disposition. Avec un `--width` différent, elle doit d'abord recalculer un
  `StyleTree` pour ce viewport : la durée `layout` inclut alors cette seconde
  cascade, qui peut dominer sur une page extrême ;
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
23 feuilles CSS pour ~2,9 Mo, 13 559 éléments et 18 633 nœuds stylés au total,
pour ~18 000 boîtes de layout. Une sonde locale (RSS après chaque étape, non
commitée) donne, en release et au viewport 800x600 :

| Étape | `chatprime` | `youtube` |
| --- | --- | --- |
| Démarrage (moteur de texte, quatre polices) | ~40 Mo | ~43 Mo |
| Parsing HTML | +5 Mo | +7 Mo |
| Feuilles de style et images | +31 Mo | +70 Mo |
| `StyleTree::compute` | +28 Mo | +19 Mo |
| Layout | +24 Mo | +8 Mo |

Le pic est atteint à la fin du layout (~128 Mo pour `chatprime`, ~147 Mo pour
`youtube`). Le plus gros bloc est toutefois constitué pendant `Page::load`, par
les styles calculés ; le layout ajoute ensuite ses boîtes. Une page vide coûte
déjà ~39 Mo après `Page::load`, contre ~23 Mo avant l'embarquement des quatre
faces Noto Sans : c'est le plancher du processus.

Le CSS de `chatprime` s'appuie massivement sur `:is()`, `:where()` et `:has()` :
on compte 1 755 occurrences de `:is(`, 4 230 de `:where(` et 583 de `:has(`
dans ses feuilles. Tant que les listes permissives n'étaient pas évaluées,
leurs règles ne matchaient jamais et une grande partie de la cascade était
évitée. Elles sont maintenant prises en charge, ce qui applique le vrai thème
sombre et augmente le nombre de déclarations retenues par élément.

Les propriétés personnalisées restent stockées en deltas chaînés : chaque style
partage le parent et n'ajoute qu'une petite couche locale. Une première version
recopiait la table héritée entière dès qu'un élément surchargeait une seule
variable (`Arc::make_mut` aplatissait le delta). Avec des milliers de variables
`--tw-*` héritées, cela faisait gonfler `StyleTree::compute` jusqu'à ~400 Mo.
La surcharge crée désormais une nouvelle couche au lieu de copier la table
parente.

Mesures release sur la machine de développement (11 décembre 2026), avant M0,
CLI avec layout réutilisé au viewport par défaut :

| Page | `load` | `layout` | `render` | Pic RSS | Mur |
| --- | --- | --- | --- | --- | --- |
| `examples/demo.html` | ~68 ms | ~0,10 ms | ~3,4 ms | ~44 Mo | ~0,07 s |
| `examples/youtube.html` | ~0,54 s | ~0,09 s | ~0,03 s | ~153 Mo | ~0,75 s |
| `examples/chatprime.html` | ~4,3 s | ~1,17 s | ~0,06 s | ~132 Mo | ~5,7 s |

L'ancienne table (~3,9 s / ~0,41 s / ~89 Mo) avait été relevée au commit
`51373bc`, avant la police Noto embarquée et plusieurs extensions CSS/layout
(grille, `-webkit-line-clamp`, bordures par côté, pseudo-éléments, etc.).
Reconstruite sur la même machine, cette révision donne ~5,7-6,5 s de `load`,
~0,73 s de layout et ~89 Mo de pic RSS pour `chatprime` : le chiffre mémoire est
reproductible, l'écart de temps vient de la charge et de la fréquence de la
machine.

L'augmentation de mémoire s'explique par trois facteurs mesurables : ~16 Mo de
plus au démarrage pour les quatre faces Noto Sans (page vide : 23 Mo → 39 Mo) ;
`ComputedStyle` qui passe de 544 à 808 octets, soit ~5 Mo pour 18 633 styles,
avant les valeurs allouées (pistes de grille, dégradés) ; et davantage de
déclarations retenues maintenant que le parseur CSS couvre plus de propriétés.
Ce n'est pas une fuite : après libération des arbres, le RSS redescend.

La CLI recalculait auparavant un second `StyleTree` à 800 px avant le layout,
alors que `Page` venait déjà de calculer les styles pour ce viewport. Les deux
arbres coexistaient : `chatprime` atteignait ~176 Mo et la durée `layout`
incluait la seconde cascade (8,7-10,2 s). La CLI réutilise désormais
`page.styles()` quand `--width` vaut 800 (le défaut) ; un second arbre n'est
payé que pour un autre viewport. Après correction : ~132 Mo et ~1,17 s
(avant M0 ; voir la section suivante).

### M0 : AST libéré et styles denses

M0a supprime l'AST CSS de la `Page` après la cascade ; M0b remplace la
`HashMap<NodeId, ComputedStyle>` par un `Vec` dense. Une sonde temporaire
(`Page::load` puis `layout(800.0)`, RSS courant lu dans `/proc/self/statm`)
donne, en release au viewport 800x600 :

| Étape | Avant M0 | M0a | M0a + M0b |
| --- | ---: | ---: | ---: |
| `chatprime`, après `load` | 105-106 Mo | 105 Mo | 88-95 Mo |
| `chatprime`, après layout | 128-129 Mo | 129 Mo | 105-112 Mo |
| `youtube`, après `load` | 140 Mo | 140 Mo | 129-131 Mo |
| `youtube`, après layout | 147-148 Mo | 147 Mo | 140-142 Mo |

M0a ne baisse pas le RSS courant par défaut, alors qu'il libère l'AST : glibc
garde les pages libres et les réutilise pour le layout, et le pic est déjà
atteint avant la libération. Avec `MALLOC_TRIM_THRESHOLD_=0`, qui force le
retour des pages libres au système, `youtube` passe de 140 à 110 Mo après
`load` et de 147 à 117 Mo après layout ; `chatprime` passe de 105 à 100 Mo
puis de 129 à 117 Mo. Le gain est donc réel, mais masqué par l'allocateur et
par le pic. Sur la CLI complète, M0a seul laisse d'ailleurs le pic inchangé
(~132 Mo pour `chatprime`, ~150 Mo pour `youtube`) : le pic avait déjà eu lieu.

M0b baisse le RSS sans trim, parce qu'il supprime des allocations au lieu de
libérer après coup : ~10-17 Mo après `load`, ~18-24 Mo après layout.

Sur la CLI complète (`--out`, qui ajoute display list et rendu), le pic reste
plus haut que ces chiffres : ~115-122 Mo pour `chatprime` et ~146-148 Mo pour
`youtube` sans trim, contre ~132 Mo et ~153 Mo avant M0. Avec
`MALLOC_TRIM_THRESHOLD_=0`, on mesure ~113 Mo et ~120 Mo. La variance de
`chatprime` (115-122 Mo) vient de l'allocateur et de l'ordre des allocations ;
c'est le pic du rendu, pas le seul `StyleTree`, qui domine désormais.

Le temps de `load` de la page extrême reste dominé par le matching des
sélecteurs et la cascade sur 23 feuilles CSS.

### M1 : IR CSS réutilisable

M1a compile les feuilles en `StyleProgram` et le garde dans `Page`. Le CSS
n'est plus reparsé pour un autre viewport : seules les conditions `@media` sont
réévaluées. La sonde relève le RSS après `load`, après layout, puis après un
restyle à 400 px, et chronomètre chaque étape.

| Étape | M0b | M1a | M1b | M1c | M1d | M1e | M1f |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `chatprime`, après `load` | 88-95 Mo | 93-94 Mo | 89 Mo | 88-89 Mo | 87 Mo | 73 Mo | 73 Mo |
| `chatprime`, après layout | 105-112 Mo | 111 Mo | 106 Mo | 106 Mo | 104-105 Mo | 91 Mo | 76 Mo |
| `chatprime`, restyle 400 px | 147 Mo en 4,56 s | 127-128 Mo en 3,6-3,8 s | 123 Mo en 3,43 s | 122-123 Mo en 3,35-3,36 s | 120 Mo en 3,20-3,22 s | 91 Mo en 3,38 s | 77 Mo en 3,31 s |
| `youtube`, après `load` | 129-131 Mo | 133 Mo | 126 Mo | 127-128 Mo | 126-127 Mo | 117-118 Mo | 117-118 Mo |
| `youtube`, après layout | 140-142 Mo | 144 Mo | 137 Mo | 135-136 Mo | 135-136 Mo | 128 Mo | 117-118 Mo |
| `youtube`, restyle 400 px | 185 Mo en 408 ms | 154 Mo en 220-233 ms | 147 Mo en 235-238 ms | 144-145 Mo en 236-237 ms | 144-145 Mo en 210 ms | 128 Mo en 233-234 ms | 118-119 Mo en 230 ms |

Le RSS au chargement de M1a est égal ou légèrement supérieur à M0b : M0b ne
gardait que la source brute, M1a garde en plus l'IR compilé. Le gain est
ailleurs. L'ancien restyle reparsait le CSS et construisait un AST temporaire :
le pic montait à 147/185 Mo et le parsing s'ajoutait à la cascade. M1a
réutilise l'IR, ce qui divise le temps de restyle de `youtube` par presque deux
et abaisse son pic de 31 Mo ; `chatprime`, dominé par le matching, gagne ~0,8 s
et 20 Mo de pic.

M1b convertit les listes internes des sélecteurs et des compounds en
`Box<[T]>` : la capacité réservée par les `Vec` disparaît, ainsi que les
allocations surdimensionnées. Le RSS retenu baisse de 4 à 7 Mo et le rendu est
identique, sans gain de temps mesurable. Le pic de la CLI complète reste
quasi inchangé (~123 Mo pour `chatprime`, ~153 Mo pour `youtube`) : il est
atteint pendant le parsing, avant la compaction de l'IR.

M1c boxe `Custom` et `Pending` dans un `CustomDeclaration` partagé. Ce sont les
seuls variants de `Declaration` qui possèdent deux `String` ; les sortir de
l'énumération ramène `Declaration` de 56 à 40 octets et `ParsedDeclaration` de
64 à 48. Le RSS retenu ne bouge presque pas, mais le pic de la CLI baisse de
3 Mo pour `chatprime` (122,7→119,7 Mo) et de 7 Mo pour `youtube`
(152,6→145,3 Mo) : les arènes de déclarations sont plus petites pendant le
parsing et la cascade. Le rendu reste identique.

M1d interne les noms et valeurs de propriétés personnalisées en `Arc<str>`
partagés par le programme. Sur `chatprime`, 6 019 chaînes distinctes
représentent 1,1 Mo de texte dupliqué : un seul `Arc` par chaîne remplace des
centaines de milliers d'octets, et appliquer une variable ne recopie plus sa
valeur. Le RSS retenu baisse de 1 à 2 Mo, le restyle passe de 3,35 à 3,20 s
pour `chatprime` et de 236 à 210 ms pour `youtube`. Le pic CLI descend à
117,8 Mo et 143,2 Mo. Le rendu reste identique.

M1e déduplique les styles calculés. Une sonde de comptage montre 18 633 nœuds
pour seulement 794 styles distincts sur `chatprime`, et 12 219 nœuds pour
1 381 styles sur `youtube` : stocker un `ComputedStyle` complet par nœud était
le plus gros poste restant. `StyleTree` ne garde plus qu'un style par valeur et
un `u32` par nœud. Le RSS retenu chute de 14 Mo sur `chatprime` (87→73 Mo après
`load`, 104→91 Mo après layout, 120→91 Mo après restyle) et de 8 à 16 Mo sur
`youtube`. La cascade ralentit d'environ 5 à 10 % : 3,20→3,38 s et 210→233 ms.
Les propriétés personnalisées portent un hash incrémental et une comparaison
rapide par pointeur ; sans cela, comparer les longues chaînes héritées faisait
passer la cascade de 3,2 à 5,5 s. Le rendu reste identique.

M1f fait suivre ce partage jusqu'au layout. Les styles uniques de `StyleTree`
sont des `Arc<ComputedStyle>` et chaque `LayoutBox` en garde un clone au lieu
de recopier 808 octets. Un `LayoutBox` passe de 936 à 136 octets. Le RSS après
layout baisse de 91 à 76 Mo sur `chatprime` et de 128 à 117 Mo sur `youtube` ;
après restyle, il passe de 91 à 77 Mo et de 128 à 118 Mo. Le pic de la CLI
descend d'environ 118 à 100 Mo pour `chatprime` et de 144 à 134 Mo pour
`youtube`. Le temps de restyle reste dans le bruit (3,31 s et 230 ms au
meilleur de trois passes) et le rendu est identique.

Avec `MALLOC_TRIM_THRESHOLD_=0`, M1a donne ~91/108/125 Mo pour `chatprime` et
~108/116/126 Mo pour `youtube` après `load`/layout/restyle. Sur la CLI complète
(`--out`), le pic M1f est ~100 Mo pour `chatprime` et ~134 Mo pour `youtube`,
contre ~118/144 Mo en M1e et ~132/153 Mo avant M0. Le programme reste donc bien
en dessous de l'AST qu'il remplace, et les styles comme les boîtes ne sont plus
dupliqués.

M1g devra réduire ce coût résiduel : arène d'opérations de sélecteurs, spans
source et éventuel internement des classes. Tant que la source brute est
conservée, l'IR s'ajoute à elle ; la cible réaliste est de rendre cet ajout
petit et prévisible, pas de faire disparaître la source.

Pour refaire l'analyse, isoler les étapes de `Page::load` avec une sonde locale
(lecture de la source, parsing HTML, parsing CSS, `StyleTree::compute`,
initialisation du texte) et relever le RSS après chacune. La sonde elle-même
n'est pas commitée : elle dépend de `/proc/self/status` et ne fait pas partie du
chemin de production.

## Profil CPU de la cascade

Sur `chatprime`, `perf record -e cycles:u -F 999` puis
`perf report --no-children --sort=symbol` donne le profil plat suivant :

| Symbole | Part |
| --- | --- |
| `CompoundSelector::matches` | ~39 % |
| `compute_style` | ~10 % |
| hachage des `HashMap` (styles, propriétés personnalisées) | ~12 % |
| `Selector::matches_from` | ~4,4 % |
| `CustomProperties::get` | ~4,4 % |
| `Dimension::resolve` | ~2,1 % |
| layout (`is_collapsible_space`, `max_content_width`, `translate_subtree_by`) | ~5,5 % |

Soit ~72 % du temps dans `nav-css`, dont l'essentiel dans le matching. La cause
principale est l'index par sélecteur le plus à droite : un sélecteur dont le
compound final se termine par `:is()`, `:where()` ou `:has()` n'a ni id, ni
classe, ni balise à indexer et tombe dans le seau universel, évalué pour chaque
élément. Les prochaines optimisations doivent partir de là (indexer les listes
permissives, éviter de redécouper l'attribut `class` à chaque comparaison,
accélérer le hachage des `NodeId`) plutôt que du layout ou du rendu.

## Outils mémoire

`/usr/bin/time -v` fournit le pic de RSS sans dépendance supplémentaire. Pour une
analyse plus fine, `valgrind --tool=massif`, `heaptrack` ou `samply` peuvent être
utilisés s'ils sont installés ; ils ne font pas partie des prérequis du projet.
