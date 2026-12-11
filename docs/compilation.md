# Compilation et cache des pages

Document de travail pour la partie « compilation » du projet : philosophie,
architecture cible, plan par étapes et journal de progression.

Il ne remplace pas [`dream.md`](dream.md), qui décrit la vision long terme, ni
[`profiling.md`](profiling.md), qui contient les mesures. Il sert à garder une
ligne directrice exécutable entre les deux.

## 1. Philosophie

Le web est traité comme un programme :

- le HTML, le CSS et le JavaScript sont des langages sources ;
- le navigateur est le compilateur et le runtime ;
- une page peut être **compilée une fois**, puis exécutée spécialisée ;
- les parties statiques sont majoritaires et ne doivent pas être recalculées.

Aujourd'hui le moteur ne lance pas de JavaScript. Ce n'est pas une limite à
contourner : c'est ce qui rend la première compilation particulièrement
tractable. Sans JS, une page est déterministe pour un contenu, un viewport et
une version de moteur donnés. On peut donc compiler, mettre en cache et
recharger sans craindre qu'un script ait changé l'état entre-temps.

Le JavaScript viendra plus tard, comme une couche dynamique posée sur une base
statique déjà compilée. L'objectif est de ne jamais reparser tout le CSS parce
qu'une classe a changé.

## 2. Décision centrale : trois représentations

| Représentation | Rôle | Durée de vie | Taille observée |
| --- | --- | --- | --- |
| Source brute | HTML/CSS original, debug, CSSOM, recompilation de secours | toute la page | ~2–4 Mo de CSS |
| AST du parseur | produire l'IR | temporaire | ~31–57 Mo |
| IR compilé | matching, cascade, mutations, cache | toute la page | cible ~6–12 Mo |

**L'AST n'est pas la représentation runtime.** C'est un artefact de parsing.
On le jette après avoir produit l'IR. On garde en revanche :

- la source brute, petite et utile pour le debug ou une reconstruction ;
- l'IR compact, indexé et éditable, qui sert au matching et aux mutations.

C'est le modèle classique : un moteur JavaScript jette l'AST après avoir produit
le bytecode ; un navigateur garde des règles CSSOM et des index de sélecteurs,
pas l'arbre syntaxique du parseur.

## 3. Ce que disent les mesures

Mesures release, viewport 800×600, 11 décembre 2026. Détails et commandes dans
[`profiling.md`](profiling.md).

| Poste | `chatprime` | `youtube` | Cause principale |
| --- | ---: | ---: | --- |
| Processus nu | ~1–3 Mo | ~1–3 Mo | binaire + allocateur |
| Quatre polices Noto | ~37 Mo | ~37 Mo | ~9 Mo par fichier de 500 Ko parsé par `fontdue` |
| Parsing HTML | +5 Mo | +7 Mo | `Node` = 80 o + attributs, chaînes et temporaires |
| CSS + images | +31 Mo | +70 Mo | CSS parsé à ~12–14× la source ; ~10–13 Mo d'images sur `youtube` |
| Styles calculés | +28 Mo | +19 Mo | 808 o par style + seaux de `HashMap` |
| Layout | +24 Mo | +8 Mo | 936 o par boîte, dont 808 o de style dupliqué |

Constats qui motivent le plan :

1. **La `HashMap<NodeId, ComputedStyle>` coûtait plus cher que les styles.**
   18 633 × 808 o = 15,1 Mo, mais 32 768 seaux × 816 o ≈ 26 Mo. Le `Vec` dense
   indexé par `NodeId`, introduit en M0b, supprime les seaux et le hachage.
2. **`LayoutBox` duplique le style.** 808 o sur 936 o par boîte, soit ~14,5 Mo
   pour 18 000 boîtes. Un handle partagé vers le style unique suffit ; M1f
   retient un `Arc<ComputedStyle>` de 16 octets, qui garde les accesseurs
   existants et ramène la boîte à 136 octets.
3. **L'AST CSS restait vivant après la cascade.** `Page` gardait `stylesheets`
   et `styles` ; l'AST ne servait plus au rendu mais pesait ~31 Mo sur
   `chatprime` et ~57 Mo sur `youtube`. M0a ne le garde plus.
4. **Les polices sont le plus gros coût fixe.** Une page blanche coûte ~39 Mo
   après `Page::load`, contre ~23 Mo avant l'embarquement des quatre faces.
5. **Le DOM n'est pas le problème principal.** 281 o/nœud effectifs, contre
   80 o pour `Node` ; le reste vient des attributs, chaînes et temporaires.

Nuance de mesure : libérer de la mémoire ne fait pas toujours baisser le RSS,
car glibc retient souvent les pages. Il faut `malloc_trim(0)` ou un allocateur
qui rend la mémoire pour mesurer la mémoire vive réelle. En production, la
mémoire libérée est au moins réutilisée. De plus, le pic RSS est un maximum :
libérer l'AST après la cascade ne peut pas faire baisser un pic déjà atteint.
Le vrai levier est de réduire les allocations à la source, comme le fait le
`Vec` dense.

## 4. Architecture cible

### 4.1 `StyleProgram` : l'IR CSS

Représentation compacte, indexée et éditable, qui remplace l'AST runtime.
État après M1a/M1b :

```rust
struct StyleProgram {
    rules: Vec<CompiledRule>,        // 3 plages + origine + source, IDs stables
    declarations: Vec<CompiledDeclaration>, // arène plate, pas de Vec par règle
    selectors: Vec<Selector>,        // arène indexée par les plages des règles
    media: Vec<MediaCondition>,
    index: StyleIndex,               // id/classe/tag/universel -> règles
    sources: Vec<Arc<str>>,          // CSS brut de chaque feuille, gardé
}
```

Principes et état :

- **fait en M1a** : règles aplaties, déclarations et sélecteurs en arènes,
  plages `Range<u32>` au lieu de `Vec` par règle, index par compound le plus à
  droite, source brute conservée, AST du parseur jeté après compilation ;
- **fait en M1b** : les listes internes des sélecteurs et des compounds sont
  des `Box<[T]>`, sans capacité réservée inutile ;
- **fait en M1c** : les déclarations personnalisées et différées sont boxées,
  ce qui ramène `Declaration` de 56 à 40 octets ;
- **fait en M1d** : les noms et valeurs de propriétés personnalisées sont
  internés en `Arc<str>` partagés par tout le programme ;
- **fait en M1e** : `StyleTree` ne stocke qu'un style par valeur distincte et un
  `u32` par nœud ; `chatprime` passe de 18 633 styles à 794 ;
- **fait en M1f** : les styles uniques sont des `Arc<ComputedStyle>` ; les
  `LayoutBox` partagent le même handle au lieu de recopier 808 octets chacun ;
- **reste pour M1g** : arène d'opérations de sélecteurs, `source_map` avec
  spans, éventuel internement des classes et identifiants ;
- IDs de règles stables dès maintenant pour préparer insertion/suppression ;
- `source_map` servira à reconstruire `cssText` ou répondre au CSSOM ;
- source brute conservée comme filet de sécurité.

L'IR M1a est déjà réutilisé par la cascade et par
`Page::styles_for_viewport` : changer de viewport ne reparse plus le CSS. M1b
réduit encore la mémoire retenue de 4 à 7 Mo sur les pages extrêmes, sans
changer le rendu. M1c abaisse surtout le pic de la CLI (3 à 7 Mo) : les
déclarations plus petites réduisent les allocations pendant le parsing et la
cascade, avant même que l'IR final ne soit compacté. M1d partage les chaînes
des propriétés personnalisées, très redondantes dans les feuilles Tailwind :
le RSS retenu baisse encore de 1 à 2 Mo et le restyle raccourcit de 0,15 s sur
`chatprime` et d'environ 25 ms sur `youtube`. M1e attaque le plus gros
poste mesuré : la plupart des nœuds partagent le même style calculé. Dédupliquer
la `StyleTree` fait passer `chatprime` de 87 à 73 Mo après chargement et de
120 à 91 Mo après restyle, au prix d'environ 5 % de temps de cascade. M1f
propage ce partage jusqu'au layout : un `LayoutBox` ne garde qu'un pointeur
compté vers le style, ce qui le ramène de 936 à 136 octets. Le layout de
`chatprime` passe de 91 à 76 Mo, celui de `youtube` de 128 à 117 Mo, et le pic
de la CLI baisse d'environ 18 et 10 Mo. Le rendu reste identique.

Cible mémoire : ~6–12 Mo pour 4 Mo de CSS, contre ~31–57 Mo aujourd'hui.

### 4.2 Styles et layout compacts

- `StyleTree` : styles distincts dans un `Vec<Arc<ComputedStyle>>`, un `u32`
  par nœud, slots vides tolérés pour les nœuds retirés du DOM ; plus de
  `HashMap`.
- `ComputedStyle` : bitflags pour les booléens, enums compacts, chaînes
  internées, `Arc` pour les valeurs partagées (dégradés, pistes de grille).
- `LayoutBox` : un `Arc<ComputedStyle>` partagé au lieu du style par valeur
  (fait en M1f). Le handle fait 16 octets ; le style n'est stocké qu'une fois
  par valeur distincte.
- Déduplication des styles identiques : faite en M1e. Les nœuds Tailwind
  partagent massivement leur style (794 styles pour 18 633 nœuds).

### 4.3 Snapshot de page

Un fichier binaire versionné, produit après le pipeline statique :

```text
magic + version + empreinte
DOM (arène, chaînes internées)
StyleProgram (IR)
StyleTree (styles par nœud)
LayoutTree (boîtes aplaties)
display list + index de hit-test + zones scrollables
images/polices référencées par empreinte
```

Clé de cache :

```text
hash(HTML + CSS + images + viewport + version moteur + version polices)
```

Invalidation v1 : tout ou rien par page. C'est grossier, mais suffisant pour
prouver « compiler une fois, recharger vite ». L'invalidation fine par
ressource et par sous-arbre vient après.

Sécurité : le cache est une donnée, pas du code. Vérifier l'empreinte, borner
les longueurs, valider les offsets, refuser une version inconnue, limiter la
taille, désactiver le cache persistant en navigation privée.

### 4.4 Mutations JavaScript et invalidation

L'IR est la base des mutations. Une mutation ne reparse pas tout le CSS.

| Mutation | Reparse CSS ? | Travail réel |
| --- | --- | --- |
| `el.style.color = ...` | non | marquer l'élément *dirty*, recalculer son style |
| `classList.add/remove` | non | recalculer les règles dépendant de cette classe |
| `setAttribute` | non | recalculer les règles dépendant de cet attribut |
| `appendChild` / `removeChild` | non | mettre à jour DOM + index, restyler le sous-arbre et ses voisins |
| `sheet.insertRule` / `<style>` modifié | seulement la règle modifiée | parser et compiler cette règle, mettre à jour l'IR |
| redimensionnement | non | réévaluer les `@media` sur l'IR |
| navigation / cache manqué | oui, pipeline complet ou snapshot | seul vrai reparse global |

Graphe de dépendances à terme :

- clés de mutation : `class`, `id`, balise, attribut, liste d'enfants, voisin,
  descendant pour `:has()` ;
- à chaque mutation, collecter les éléments *dirty* ;
- restyler uniquement ces éléments, dans l'ordre de l'arbre ;
- propager les propriétés héritées ;
- marquer layout/peinture *dirty* selon la propriété.

`getComputedStyle()` doit déclencher un flush synchrone des styles *dirty*.

Cas difficiles, à traiter conservativement d'abord :

- `:has()` : une modification de descendant affecte un ancêtre ;
- `+`, `~`, `:nth-child` : une modification de liste d'enfants affecte les
  voisins ;
- `insertRule` au milieu : l'ordre de cascade change ;
- `NodeId` : suppression de nœuds ⇒ tombstones ou free-list, slots de style
  vides.

### 4.5 Passes de compilation

Optimisations statiques, sans changer le comportement :

- **CSS mort** : collecter les tags/classes/ids présents dans le DOM, retirer
  les règles dont le compound le plus à droite exige une clé absente. Être
  conservateur avec `:is()`, `:where()`, `:has()`, `:not()` et les attributs.
- **Sous-arbres morts** : `display:none`, `head`, `script`, `style`, `template`.
  Garder le DOM pour `:has()`, sauter layout/peinture, calculer les styles à la
  demande si JS peut révéler le sous-arbre.
- **Déduplication** : styles identiques, chaînes, déclarations.
- **Spécialisation** : index de sélecteurs, jeu de règles propre à la page,
  programme de matching.

Avec JS, l'élimination doit rester réversible : garder la source et un index des
règles « froides » pour les réactiver si une classe inconnue apparaît.

## 5. Plan

| Étape | Objectif | Livrable | Critère d'acceptation |
| --- | --- | --- | --- |
| **M0** | Ne plus garder l'AST et densifier les styles | sources CSS brutes conservées, `StyleTree` en `Vec`, `styles_for_viewport` reparse à la demande | mémoire en baisse, tests verts |
| **M1** | IR CSS compact | `StyleProgram` + index, utilisé par la cascade et le restyle | plus de reparse au changement de viewport, pic de restyle en baisse |
| **M2** | Snapshot de page | `nav-cache`, clé de contenu, chargement chaud | `chatprime` chaud < ~0,5 s, pixels identiques |
| **M3** | Invalidation par ressource | empreintes HTML/CSS/images, recompilation ciblée | une modification locale ne recompile que le nécessaire |
| **M4** | Spécialisation par site | règles utiles, sélecteurs compilés, parties statiques/dynamiques | gain mesurable sur le corpus |
| **M5** | Préparation JS | DOM mutable, API d'édition CSS, flush de styles | mutations sans reparse global |
| **M6** | JS | parsing, inférence, monomorphisation | plus tard, projet de recherche |

### M0 — jeter l'AST, densifier les styles

**M0a — jeter l'AST.**

- `Page` garde `Vec<String>` (CSS brut) au lieu de `Vec<StyleSheet>`.
- Le parsing initial reste parallèle : les feuilles sont parsées une fois pour
  la cascade, puis l'AST est libéré.
- `Page::stylesheet_count()` remplace `Page::stylesheets().len()`.
- `Page::styles_for_viewport(width)` reparse la source brute et calcule les
  styles pour un autre viewport. C'est un pont temporaire avant l'IR.
- Le CLI réutilise `page.styles()` au viewport par défaut et appelle
  `styles_for_viewport` sinon.

**M0b — `StyleTree` en `Vec` dense.**

- `StyleTree` stocke `Vec<ComputedStyle>` indexé par `NodeId::index()` au lieu
  d'une `HashMap<NodeId, ComputedStyle>`.
- `Document::node_count()` et `NodeId::index()` exposent l'emplacement dans
  l'arène ; les slots restent valides pour les nœuds détachés.
- `StyleTree::get()` reste l'API publique ; le layout et la peinture ne voient
  pas le changement.

Cette étape ne verrouille rien : la source est conservée, donc l'IR peut être
construit ensuite. Le `Vec` réduit immédiatement la mémoire et prépare les
slots vides dont auront besoin les mutations du DOM. Les mesures sont dans
[`profiling.md`](profiling.md).

### M1 — IR CSS compact

**M1a — `StyleProgram` et source partagée.**

- `StyleProgram` compile la feuille utilisateur et les feuilles auteur dans des
  arènes plates : règles, sélecteurs, déclarations, conditions `@media`.
- Une règle ne contient plus de `Vec` : elle référence ses plages avec
  `Range<u32>`, son origine et sa feuille source.
- L'index par compound le plus à droite est construit une fois, dans l'IR.
- `StyleSheet` devient la représentation du parseur et porte sa source en
  `Arc<str>` ; `Page` garde le `StyleProgram`, pas l'AST.
- `StyleTree::compute_with_program` réutilise l'IR ;
  `Page::styles_for_viewport` ne reparse plus le CSS.
- `Declaration` est ramené de 144 à 56 octets en boxant le seul variant
  `Padding`, ce qui divise le coût des déclarations par plus de deux.

**M1b — conteneurs compacts.**

- Les listes de compounds, combinateurs, classes, attributs et pseudo-classes
  deviennent des `Box<[T]>` : la capacité réservée par `Vec` disparaît.
- Le parseur utilise un petit `Builder` local, puis convertit une seule fois.
- Aucun changement de matching ni de cascade ; les tests existants couvrent le
  comportement.
- Résultat : 4 à 7 Mo de moins sur les pages extrêmes, rendu identique.

**M1c — déclarations personnalisées boxées.**

- `Custom` et `Pending` partagent un `CustomDeclaration` boxé : ce sont les
  seuls variants qui possèdent deux `String`.
- `Declaration` passe de 56 à 40 octets, `ParsedDeclaration` de 64 à 48.
- Les déclarations typées restent inchangées ; les valeurs brutes ne sont
  désallouées qu'après la cascade.
- Résultat : pic CLI en baisse de 3 à 7 Mo, rendu identique.

**M1d — internement des propriétés personnalisées.**

- Le `ProgramBuilder` partage les noms et valeurs `--*` égaux : un seul `Arc<str>`
  par chaîne distincte au lieu d'une copie par déclaration.
- `CustomProperties` conserve elle aussi des `Arc<str>`, sans recopier la valeur
  à chaque application.
- Sur `chatprime`, 6 019 noms/valeurs personnalisés distincts remplacent des
  centaines de milliers d'octets dupliqués.
- Résultat : RSS retenu en baisse de 1 à 2 Mo, restyle `chatprime` 3,35→3,2 s et
  `youtube` 236→210 ms, rendu identique.

**M1e — styles calculés dédupliqués.**

- La mesure avant optimisation montre 18 633 nœuds mais seulement 794 styles
  distincts sur `chatprime`, et 12 219 nœuds pour 1 381 styles sur `youtube`.
- `StyleTree` stocke donc un `Vec<Arc<ComputedStyle>>` unique et un `Vec<u32>`
  par nœud. `get` résout l'identifiant ; l'API publique ne change pas.
- L'internement se fait pendant la cascade : le style temporaire d'un nœud est
  consommé immédiatement, pas conservé jusqu'à la fin.
- Une empreinte rapide choisit le seau ; l'égalité complète confirme. Les
  propriétés personnalisées portent un hash incrémental et un fast path de
  comparaison par pointeur, sinon comparer les longues chaînes héritées coûtait
  plus de deux secondes.
- Résultat : `chatprime` 87→73 Mo après `load` et 120→91 Mo après restyle ;
  `youtube` 126→117 Mo et 144→128 Mo. Temps de cascade +5 à 10 %, rendu
  identique.

**M1f — styles partagés par les boîtes de layout.**

- Un `LayoutBox` contenait une copie complète de `ComputedStyle` : 808 octets
  sur 936 par boîte, soit ~14 Mo pour 18 000 boîtes.
- Les styles uniques de `StyleTree` sont désormais des `Arc<ComputedStyle>`, et
  chaque `LayoutBox` en garde un clone. Les accesseurs existants continuent de
  fonctionner par `Deref`.
- `StyleTree::shared` fournit le handle pendant la construction ; les styles
  égaux restent donc partagés jusque dans le layout.
- `LayoutBox` passe de 936 à 136 octets. Le layout de `chatprime` descend de 91
  à 76 Mo et celui de `youtube` de 128 à 117 Mo ; le pic CLI baisse de 118 à
  100 Mo environ et de 144 à 134 Mo. Le rendu reste identique.
- Un test vérifie que deux boîtes sœurs de même style partagent le même `Arc` et
  qu'une boîte au style différent n'est pas confondue.

**M1g — internement et spans (à venir).**

- Étendre l'internement aux classes et identifiants si la mesure le justifie.
- Remplacer les listes internes des sélecteurs par une arène d'opérations.
- Ajouter les spans source pour le CSSOM et le debug.
- Mesurer avant/après ; ne pas complexifier sans gain démontré.

Les résultats M1a–M1f sont dans [`profiling.md`](profiling.md). Le
principal gain de M1a n'est pas le RSS au chargement, proche de M0b, mais le
restyle : plus d'AST temporaire, un pic nettement plus bas et un temps divisé
sur `youtube`. M1b baisse la mémoire retenue, M1c le pic de compilation, M1d
réduit les chaînes retenues, M1e supprime la copie d'un style complet par nœud
et M1f supprime la copie d'un style complet par boîte de layout.

### M2 — snapshot

- Format binaire versionné, sections alignées, IDs `u32`.
- Sérialiser DOM, IR, styles, layout, display list, index de hit-test.
- CLI `--cache <dir>` et benchmark froid/chaud.
- Valider l'empreinte et les bornes à la lecture.

## 6. Invariants

1. L'AST n'est jamais la représentation runtime.
2. Le snapshot contient l'IR, pas seulement la display list.
3. Une mutation de style, de classe ou de DOM ne reparse pas le CSS.
4. Une mutation de feuille de style ne reparse que la règle modifiée.
5. Les IDs doivent rester valides quand le DOM devient mutable (tombstones ou
   générations).
6. L'invalidation commence conservatrice, puis se raffine avec les mesures.
7. Pas de JavaScript avant que le cache statique et l'IR soient stables.
8. Chaque étape est mesurée avant/après et documentée.

## 7. Journal de progression

| Date | Commit | Étape | Changement | Mesure |
| --- | --- | --- | --- | --- |
| 2026-12-11 | `5e5d9ae` | — | Création du document | — |
| 2026-12-11 | `0c35a01` | M0a | Sources CSS brutes, AST libéré | sans trim le RSS courant ne bouge pas ; avec trim `youtube` 140→110 Mo |
| 2026-12-11 | `754cf4d` | M0b | `StyleTree` en `Vec` dense | load `chatprime` 105→88-95 Mo, `youtube` 140→129-131 Mo ; layout 129→105-112 Mo, 147→140-142 Mo |
| 2026-12-11 | `e0b2ea5` | M1a | `StyleProgram` réutilisé, AST jeté après compilation | load proche de M0b ; restyle `youtube` 408→220 ms et pic 185→154 Mo, `chatprime` 4,6→3,6-3,8 s et pic 147→127-128 Mo |
| 2026-12-11 | `0c4b737` | M1b | Listes de sélecteurs et de compounds en `Box<[T]>` | load 93-94→89 Mo et 133→126 Mo ; layout 111→106 Mo et 144→137 Mo ; restyle 127→123 Mo et 154→147 Mo ; rendu identique |
| 2026-12-11 | `6ee58b5` | M1c | `Custom`/`Pending` boxés, `Declaration` 56→40 o | pic CLI 122,7→119,7 Mo et 152,6→145,3 Mo ; RSS retenu stable ; rendu identique |
| 2026-12-11 | `67b877f` | M1d | Noms/valeurs `--*` internés en `Arc<str>` | RSS retenu −1 à −2 Mo ; restyle `chatprime` 3,35→3,2 s, `youtube` 236→210 ms ; pic CLI 119,7→117,8 Mo et 145,3→143,2 Mo ; rendu identique |
| 2026-12-11 | `0201d4a` | M1e | `StyleTree` dédupliqué : 794 styles pour 18 633 nœuds | load 87→73 Mo et 126→117 Mo ; layout 104→91 Mo et 135→128 Mo ; restyle 120→91 Mo et 144→128 Mo ; cascade +5-10 %, rendu identique |
| 2026-12-11 | `b4a2e53` | M1f | `LayoutBox` partage `Arc<ComputedStyle>` : 936→136 o | layout 91→76 Mo et 128→117 Mo ; restyle 91→77 Mo et 128→118 Mo ; pic CLI 118→100 Mo et 144→134 Mo ; rendu identique |

## 8. Questions ouvertes

- Format binaire maison ou dépendance de sérialisation ? Le projet limite les
  dépendances ; un format explicite avec magic/version/sections est préférable
  au départ.
- Compression du snapshot ? À mesurer : le coût CPU peut dépasser le gain.
- Fidélité CSSOM : jusqu'où reconstruire `cssText` depuis l'IR ? Garder la
  source et les spans couvre les cas importants.
- Invalidation `:has()` : index de descendants ou marquage conservateur des
  ancêtres ?
- `NodeId` : tombstones ou générations ? Impact sur le `Vec<ComputedStyle>`.
- Polices : chargement paresseux des faces, sous-ensemble latin, ou police
  variable ? Le compromis couverture Unicode / mémoire doit être explicite.
- Allocateur : garder glibc + `malloc_trim`, ou adopter un allocateur qui rend
  la mémoire ?
- Cache persistant : taille maximale, LRU, navigation privée, intégrité.

## 9. Reproduire les mesures

```sh
./scripts/check.sh
cargo build --workspace --release
/usr/bin/time -v target/release/nav examples/chatprime.html > /dev/null
```

Pour la mémoire par étape, utiliser une sonde locale (RSS après parsing HTML,
après sous-ressources, après cascade, après layout). La sonde n'est pas
commitée : elle dépend de `/proc/self/status` et ne fait pas partie du chemin de
production.

## 10. Voir aussi

- [`dream.md`](dream.md) — vision long terme.
- [`profiling.md`](profiling.md) — mesures CPU/mémoire et méthodologie.
- [`architecture.md`](architecture.md) — architecture actuelle.
- [`prochaines-etapes.md`](prochaines-etapes.md) — état fonctionnel et limites.
