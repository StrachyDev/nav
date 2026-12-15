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
| **M6** | JS | parsing, inférence, monomorphisation, code natif | M6a et M6b en crate isolée (`nav-js`), voir ci-dessous |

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

### M6a — compilateur JS isolé : inférence et monomorphisation

Décision : commencer la partie JavaScript de [`dream.md`](dream.md) sans
attendre M2, dans la crate `nav-js`. Elle ne dépend d'aucune autre crate du
workspace et aucune ne dépend d'elle ; l'invariant 7 reste vrai pour le moteur.

Pipeline :

1. **Parsing et résolution** (`lexer`, `parser`). Sous-ensemble volontairement
   petit : valeurs primitives (`number`, `string`, `boolean`, `null`,
   `undefined`), `let`/`const`, `if`, `while`, `for`, `break`/`continue`,
   fonctions déclarées au premier niveau et appels directs, opérateurs
   arithmétiques, de comparaison, `===`/`!==`, `&&`/`||`, `?:`, `typeof`,
   `++`/`--` et affectations composées. Les noms deviennent des slots. Tout le
   reste est refusé (`Unsupported`) : `==`, `var`, objets, tableaux, fermetures,
   globales, zone morte temporelle, surrogates isolés, identifiants non ASCII.
   Rien n'est approché.
2. **Inférence par signature d'appel** (`infer`). Un type est un ensemble de
   genres primitifs. Chaque fonction est analysée une fois par combinaison de
   types d'arguments rencontrée : c'est une spécialisation. Une liste de travail
   itère jusqu'au point fixe : le corps est retypé tant que les types de ses
   variables changent (variable dont le type change dans une boucle), et les
   appelants sont retypés quand un type de retour grandit (récursion). Les
   variables sont typées sans tenir compte du flot. Au-delà de 8
   spécialisations, les signatures suivantes partagent une version générique.
3. **IR typé** (`ir`). Avec des types connus, un opérateur devient une
   opération typée (`num.add`, `str.concat`, `num.lt`, ...) et chaque
   conversion implicite un nœud `Convert` explicite, plié s'il porte sur une
   constante ; `typeof` d'une valeur de type connu devient `typeof<number>(x)`,
   sans répartition. Avec une union, une opération `Dynamic` garde la
   sémantique JavaScript. La descente ne supprime jamais une lecture de
   variable : seules les opérations sur des constantes sont pliées, pour que
   les passes suivantes voient toutes les utilisations.
4. **Réutilisation des spécialisations chaîne** (`reuse`), l'exemple de
   `dream.md` : si un paramètre d'une spécialisation n'est utilisé que converti
   en chaîne et qu'une spécialisation `string` existe déjà, l'appel convertit
   l'argument lui-même et utilise celle-ci. Chaque lecture du paramètre doit
   être une conversion en chaîne : un `typeof b`, un `b === 1` ou un test de
   `b` l'interdit, et la spécialisation est gardée. Valide parce que
   convertir une primitive n'a pas d'effet de bord ; à revoir quand les objets
   arriveront (`toString` utilisateur).
5. **Exécution** (`exec`). En M6a, sans code natif (ajouté par M6b) : un
   interprète exécute l'IR et, en mode vérifié, contrôle chaque valeur contre
   son type inféré (paramètres, variables, retours, résultat de chaque
   expression). Une inférence fausse devient une erreur interne, pas un
   mauvais résultat.

Sur l'exemple de `dream.md` :

```text
<script>
  let x: number, s: string, m: string
  x = add<number, number>(1, 2)
  s = add<string, string>("a", "b")
  m = add<string, string>("Hello! Here is a number: ", "354")
  ...
add<number, number>(a, b) -> number
  return num.add(a, b)

add<string, string>(a, b) -> string
  return str.concat(a, b)
```

`add<string, number>` a disparu, `354` est devenu `"354"` à la compilation, et
aucune opération dynamique ne reste.

Vérification :

- valeurs de référence relevées avec Node.js 24 (V8) : `Number::toString`,
  `StringToNumber`, chaque opérateur sur des littéraux, à travers une
  spécialisation typée et à travers des unions, dans les deux interprètes ;
- tests différentiels, compilés puis comparés à l'interprète de référence :
  1 200 programmes aléatoires, 200 programmes ciblés sur la réutilisation (avec
  et sans utilisation qui l'interdit ; elle s'applique ou est refusée chaque
  fois au moins 30 fois) et 100 boucles à type changeant ;
- comparaison ponctuelle avec Node.js sur 1 200 programmes aléatoires (hors
  tests, pour valider l'interprète de référence lui-même) ;
- trois mutations font échouer les tests : règle de typage de `||`, ordre des
  chaînes en UTF-8 au lieu d'UTF-16, et l'ancien repli de `typeof x` en
  constante. Ce dernier était un vrai bug, trouvé en relecture : il cachait
  une lecture de `b` à la passe de réutilisation, et `f("x", 1)` dans
  `function f(a, b) { return a + b + typeof b; }` donnait `"x1string"` au lieu
  de `"x1number"`. Un test de non-régression le couvre ;
- limites : profondeur d'imbrication du parseur, budget de pas et profondeur
  d'appel dans les deux interprètes ; le compilateur tourne sur un fil à pile
  connue, et une panique devient une erreur interne.

**Benchmark intégré** : `cargo run -p nav-js --release -- bench [--runs N]
[fichiers.js]` compile chaque charge, vérifie que le résultat du programme
compilé est celui de l'interprète de référence, puis donne les médianes des
temps de compilation et d'exécution, et le nombre d'opérations exécutées qui
ont dû regarder le type d'une valeur. Ce dernier chiffre ne dépend pas de la
machine.

Mesures release, Windows 11, machine au repos, 11 décembre 2026, médiane de
7 exécutions (`nav-js bench --runs 7`) :

| Charge | Compilation | Référence | Compilé | Accélération | Spéc. | Répartition dynamique |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `fib` (fib 24) | 16 µs | 40,5 ms | 37,2 ms | 1,09× | 1 | 525k → 0 |
| `numeric-loop` | 13 µs | 64,2 ms | 60,9 ms | 1,05× | 0 | 1,8M → 0 |
| `collatz` | 30 µs | 55,8 ms | 53,6 ms | 1,04× | 1 | 1,6M → 0 |
| `dream-add` | 29 µs | 41,3 ms | 38,5 ms | 1,07× | 2 | 180k → 0 |
| `string-build` | 12 µs | 2,2 ms | 2,2 ms | 1,01× | 0 | 15k → 0 |
| `typeof-dispatch` | 24 µs | 52,2 ms | 50,2 ms | 1,04× | 3 | 800k → 0 |
| `union-loop` | 15 µs | 57,5 ms | 62,3 ms | 0,92× | 0 | 900k → 167k (−81 %) |

`typeof-dispatch` gagnait 1,27× quand `typeof x` était plié en constante ;
l'opération typée qui le remplace (voir le bug ci-dessus) évalue encore son
opérande.

Lecture : l'inférence supprime toute la répartition dynamique des charges
monomorphes et 81 % sur la charge à union. Le temps ne suit pas encore, car
les deux côtés sont des interprètes d'arbre : le compilé saute le test de type,
mais garde les valeurs étiquetées, les clones de `Arc`, l'allocation des
variables à chaque appel et le parcours de l'arbre, qui dominent. Le gain réel
viendra d'un backend qui exploite les types (valeurs non boxées, puis code
natif) ; ces compteurs sont ce sur quoi il s'appuiera.

Reste ouvert pour la suite de M6 :

- backend : traité par M6b (code natif Cranelift) ;
- typage sensible au flot (`let x; x = 5` donne aujourd'hui
  `undefined|number`), éclatement des unions par produit cartésien ;
- parseur complet : garder le parseur maison ou adopter une crate de parsing
  JavaScript, l'AST restant la frontière ;
- objets, fermetures, puis branchement au DOM (M5).

### M6b — code natif avec Cranelift

Décision : viser la vitesse maximale avec du code machine généré à la volée
par Cranelift. LLVM produirait un code un peu meilleur sur les boucles
chaudes, mais compile 10 à 100 fois plus lentement, ce qui ne convient pas à
un navigateur ; WebAssembly avec wasmtime passerait lui-même par Cranelift, en
ajoutant une cage et une dépendance plus lourdes. LLVM reste une piste pour un
dernier étage appliqué au code mis en cache sur disque.

Ce choix revient sur une règle du workspace : exécuter du code généré demande
du `unsafe`. `nav-js` a donc sa propre table de lints, avec
`unsafe_code = "deny"` au lieu de `forbid`, et seul `src/native.rs` l'autorise.
Il contient trois blocs `unsafe`, chacun justifié par un commentaire `SAFETY`
(exigé par `clippy::undocumented_unsafe_blocks`) : convertir l'adresse du code
en pointeur de fonction, l'appeler, et libérer la mémoire du code quand le
programme est détruit. Le reste du navigateur garde `forbid`.

Périmètre : une spécialisation est compilée quand toutes ses valeurs sont des
nombres (`f64`), des booléens (`i8`), `undefined` ou `null` (sans donnée), que
chaque opération est prise en charge, et qu'elle n'appelle que des
spécialisations compilées. Les chaînes et les unions demandent des valeurs sur
le tas et de la répartition dynamique : elles restent dans l'interprète typé,
qui appelle le code natif quand il le peut. La même liste d'opérations sert au
test d'éligibilité et à la génération ; une opération inattendue est une
erreur interne, et le vérificateur de Cranelift est activé.

Sûreté :

- le code généré ne lit et n'écrit que sa pile, un contexte `repr(C)` (offsets
  calculés avec `offset_of!`) et les tableaux d'arguments et de résultat de son
  point d'entrée. Une inférence fausse donnerait une valeur fausse, comparée
  par les tests à l'interprète de référence, jamais un accès mémoire hors de
  ces zones ;
- il ne contient aucun `trap` : chaque appel et chaque itération consomment du
  carburant, chaque appel contrôle la profondeur, et une erreur pose un statut
  puis remonte toutes les trames. `%` passe par une fonction Rust
  `extern "C"` qui ne panique pas ;
- la profondeur d'appel est plafonnée à 1 000 quel que soit `Limits`, ce qui
  protège aussi les interprètes contre un débordement de pile.

Vérification :

- chaque programme de tous les tests (conversions, compilation, différentiels,
  natif) tourne de trois façons, interprète de référence, interprète typé
  vérifié et code natif, et les trois résultats doivent être égaux ;
  `Program::interpret` garde l'interprète vérifié accessible ;
- un générateur de programmes numériques (boucles, NaN, `-0`, `%`, `!==`,
  `&&`, `||`, `!`, conversions de booléens) : 300 programmes, dont plus de 90 %
  obtiennent du code natif ;
- limites : boucle infinie dans le script natif et dans une fonction native
  appelée par un script interprété, récursion native sans fin, profondeur
  demandée de `u32::MAX` ;
- mutations : remplacer `<` par `<=` dans le code natif fait échouer trois
  tests. Supprimer la remontée du statut après un appel n'en fait échouer
  aucun : le statut reste posé et l'exécution se termine de toute façon en
  erreur, la remontée évite seulement du travail inutile.

Mesures release, Windows 11, 11 décembre 2026, médiane de 9 exécutions
(`nav-js bench --runs 9`). « + compilation » compte la construction de l'IR
et la génération du code avec l'exécution, comme une page qui charge et
exécute le script une fois :

| Charge | Génération | Référence | IR interprété | Natif | Accélération | + compilation | Spéc. natives |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `fib` (fib 24) | 558 µs | 39,5 ms | 36,8 ms | 451 µs | 87,5× | 38,3× | 2/2 |
| `numeric-loop` | 313 µs | 64,8 ms | 59,2 ms | 2,9 ms | 22,3× | 20,0× | 1/1 |
| `collatz` | 654 µs | 59,3 ms | 55,5 ms | 2,2 ms | 26,5× | 20,2× | 2/2 |
| `dream-add` | 235 µs | 42,0 ms | 39,9 ms | 37,9 ms | 1,1× | 1,1× | 1/3 |
| `string-build` | — | 2,2 ms | 2,1 ms | 2,1 ms | 1,0× | 1,0× | 0/1 |
| `typeof-dispatch` | — | 53,4 ms | 51,1 ms | 51,0 ms | 1,0× | 1,0× | 0/4 |
| `union-loop` | — | 97,0 ms | 76,8 ms | 79,8 ms | 1,2× | 1,2× | 0/1 |

Lecture : là où les valeurs sont numériques, le code natif va 20 à 90 fois
plus vite que l'interprète de référence, et générer le code coûte 0,2 à
0,7 ms, rentabilisé dès qu'un script tourne plus d'environ une milliseconde.
Les charges à chaînes, à `typeof` ou à unions n'en profitent pas encore :
leurs spécialisations restent interprétées. Les temps des charges interprétées
varient d'une série à l'autre sur cette machine (`union-loop` : 57 à 97 ms en
référence) ; les accélérations natives, elles, sont stables d'une série à
l'autre.

**Comparaison avec V8.** Les accélérations ci-dessus se mesurent contre
l'interprète de référence de `nav-js`, pas contre un vrai navigateur. Mesure
manuelle des mêmes sources dans un seul processus Node.js 24.21 (V8), même
machine, même jour : premier lancement (analyse, compilation et exécution,
l'équivalent de « + compilation ») et médiane de 9 exécutions à chaud.

| Charge | `nav-js` natif | `nav-js` + compilation | V8, premier lancement | V8, à chaud |
| --- | ---: | ---: | ---: | ---: |
| `fib` | 0,45 ms | 1,03 ms | 1,02 ms | 0,74 ms |
| `numeric-loop` | 2,9 ms | 3,2 ms | 5,8 ms | 4,2 ms |
| `collatz` | 2,2 ms | 2,9 ms | 1,4 ms | 0,73 ms |
| `dream-add` (interprété en partie) | 37,9 ms | 38,2 ms | 3,2 ms | 1,4 ms |
| `string-build` (interprété) | 2,1 ms | 2,1 ms | 0,29 ms | 0,08 ms |
| `typeof-dispatch` (interprété) | 51,0 ms | 51,0 ms | 0,73 ms | 0,08 ms |
| `union-loop` (interprété) | 79,8 ms | 79,8 ms | 2,3 ms | 1,2 ms |

Sur le calcul numérique pur, le code natif fait jeu égal avec V8 au premier
lancement et le dépasse sur `fib` et `numeric-loop`. V8 garde l'avantage sur
`collatz`, probablement parce qu'il l'exécute en entiers 32 bits (`%` et
`/ 2` y seraient bien moins chers qu'un `fmod` flottant appelé en fonction) ;
cette explication n'est pas mesurée. Partout où `nav-js` interprète
encore, V8 est 10 à 600 fois plus rapide : c'est là que se trouve le gros du
travail restant.

Non vérifié : Linux et macOS. Le code ne dépend pas de la plateforme et
Cranelift les prend en charge, mais seule la machine Windows a exécuté ces
tests.

Suite de M6b :

- chaînes en code natif (valeurs sur le tas, appels au runtime pour
  concaténer et comparer) ;
- entiers 32 bits quand l'inférence le prouve, et `%` en ligne au lieu d'un
  appel à `fmod` ;
- unions en code natif : valeur étiquetée et répartition, ou éclatement par
  produit cartésien au point d'appel ;
- appels du code natif vers l'interprète, pour compiler une fonction même
  quand elle appelle une fonction non compilée ;
- mise en cache du code natif sur disque (rejoint M2), puis LLVM comme dernier
  étage pour le code chaud.

### Feuille de route du moteur JavaScript

Décision du 11 décembre 2026 : écrire le moteur JavaScript entièrement, sans
reprendre un moteur existant. Étapes, chacune testée contre Node.js, mesurée
avec `nav-js bench`, documentée ici et commitée à part :

| # | Étape | Contenu | Ce que ça débloque |
| --- | --- | --- | --- |
| ✅ | Socle (M6a, M6b) | inférence, monomorphisation, code natif numérique | l'idée de `dream.md` validée |
| ◐ 1 | Objets et tableaux (M6c) | fait : littéraux, propriétés, `length`, comptage de références et passe de cycles ; reste : typage des propriétés, propriété déduite à la compilation (couche 1) | manipuler des données |
| ✅ 2 | Fonctions comme valeurs (M6d) | fait : fonctions anonymes, `=>`, fermetures, méthodes, `this`, `call`/`apply`/`bind` ; reste pour l'étape 4 : `new`, prototypes, `arguments`, paramètres par défaut et reste | les callbacks |
| ✅ 3 | Bibliothèque de base (M6e) | fait : `Math`, méthodes des chaînes, des tableaux et des nombres, `Object`, `JSON`, `console` ; reste : expressions régulières, `Map`/`Set`, `Date`, `localeCompare`, `toPrecision` | le code utilitaire courant |
| ◐ 4 | Reste de la syntaxe (M6f…) | fait (4a, 4c, 4d, 4e, 4f) : `==`, `**`, opérateurs bit à bit, `??`, `?.`, virgule, `void`, gabarits, `do`, `switch`, étiquettes, `var`, `in`, `delete`, chaînes de prototypes, accesseurs, `Object.create`, `defineProperty`, `throw`, `try`/`catch`/`finally`, `Error` et ses sortes, `new`, `instanceof`, classes, `extends`, `super`, champs, paramètres de reste, déstructuration, étalement, paramètres par défaut, `for…of`, `for…in` ; reste : générateurs (refusés) | du code écrit comme sur le web |
| ✅ 5 | Asynchrone (M6l, M6n) | fait : promesses, microtâches, `async`/`await` ; refusé : générateurs, `for await`, `await` dans `finally` | le code qui attend le réseau |
| ◐ 6 | Branchement au navigateur (M6q…) | fait (6a à 6f) : royaume de plusieurs scripts, minuteries et tâches, objets de l'hôte, premières liaisons DOM, événements, branchement dans le moteur et le visualiseur sur option (fonctionnalité `scripts`), objet global (`window`), `arguments`, symboles (M6aa) ; reste : protocole `Symbol.iterator`, constructeurs (`new Event`, `Image`), collections, styles, `fetch`, mesures de mise en page, invalidation fine dans le moteur (M5) | les premiers sites interactifs |
| 7 | Vitesse partout | code natif pour chaînes et objets, entiers 32 bits | rattraper V8 hors calcul |
| 8 | Vidéo | `<video>`, Media Source Extensions, décodage par FFmpeg en processus séparé (VP9, AV1, Opus), sortie audio, synchronisation | YouTube, avec les étapes 4 à 6 |

**Plan de l'étape 8, décidé le 11 décembre 2026 : le décodage est confié à
FFmpeg, lancé comme un programme séparé.** Écrire nos propres démultiplexeurs
et décodeurs n'est pas réaliste ; c'est la seule exception à « tout écrire
nous-mêmes », qui vaut pour le moteur JavaScript. Le navigateur envoie les
morceaux reçus (MP4 fragmenté ou WebM, tels que les fournit Media Source
Extensions) à un processus `ffmpeg` et reçoit en retour les images
décodées et l'audio en PCM, par des tubes. Ce choix plutôt que la liaison à
`libavcodec` :

- isolement : FFmpeg est du C qui lit des fichiers venus du web ; un plantage
  ou une faille reste dans son processus, que l'on pourra restreindre, comme
  Chrome et Firefox isolent leurs décodeurs ;
- invariant 7 conservé : aucun `unsafe` ni FFI dans le workspace ;
- licence : FFmpeg n'est pas lié au code de Nav, qui reste en MPL-2.0 (voir
  `docs/licences.md`) ;
- coût : une vidéo 1080p à 30 images/s fait passer environ 90 Mo/s de
  YUV 4:2:0 par le tube, supportable ; la liaison directe reste possible si
  une mesure montre un goulot.

Codecs : seulement ceux sans redevance de brevets, VP9, AV1 et Opus, que
YouTube sert aux navigateurs qui les annoncent ; H.264, HEVC et AAC sont
refusés (`MediaSource.isTypeSupported` répond non) tant que la question des
brevets n'est pas tranchée. Reste à écrire de notre côté : l'API Media
Source Extensions et `<video>` côté JavaScript, la synchronisation de l'image
et du son, la sortie audio (une petite dépendance, à choisir), et l'affichage
des images dans le rendu. Le goulot pour YouTube reste son lecteur, un gros
programme JavaScript qui demande les étapes 4 à 6 terminées.

La progression se mesurera aussi avec test262, la suite de conformité
officielle d'ECMAScript, dès que le moteur saura exécuter son harnais.

**Gestion mémoire : déterministe, sans ramasse-miettes traçant.** Le
JavaScript n'écrit pas qui possède quoi et crée des cycles en permanence ;
même `Rc` en Rust fuit sur un cycle. Trois couches, dans l'ordre :

1. propriété déduite à la compilation : un objet dont l'analyse prouve qu'il
   ne survit pas à sa portée est libéré à la fin de celle-ci, sans coût à
   l'exécution (à faire après l'étape 1, comme optimisation) ;
2. comptage de références pour le reste : un objet est libéré dès que sa
   dernière référence disparaît ;
3. une passe de détection de cycles, qui n'examine que les objets comptés et
   libère les cycles devenus inaccessibles. Ce n'est pas un collecteur qui
   parcourt toute la mémoire en arrêtant tout, mais c'est bien un mécanisme de
   nettoyage : la seule autre option était de laisser fuir les cycles jusqu'à
   la fermeture de la page, refusée car une page ouverte des heures verrait sa
   mémoire grossir sans fin.

QuickJS suit les couches 2 et 3 (comptage de références et suppression des
cycles, « pour un comportement déterministe »). Le JavaScript n'ayant pas de
destructeurs, la stratégie n'est pas observable par les scripts : elle reste
derrière une petite interface et pourra changer. `nav-js bench` rapportera le
nombre d'objets vivants et leur pic.

**Pas de compilation JavaScript → Rust → `rustc`.** Le vérificateur d'emprunts
de Rust vérifie la propriété mais ne la devine pas : pour émettre du Rust qui
compile, le compilateur devrait déjà la connaître, sinon tout devient
`Rc<RefCell<…>>` et Rust ne prouve plus rien. Surtout, `rustc -O` a mis 2,8 s
(1,1 s sans optimisation) pour un `fib` de dix lignes sur la machine de mesure,
contre 0,2 à 0,7 ms de génération Cranelift, et il faudrait embarquer `rustc`
et LLVM dans le navigateur. On garde l'idée utile : les notions de propriété
(possédé, emprunté, partagé) entreront dans l'IR typé avec une passe de
vérification, et LLVM pourra servir plus tard en lui donnant directement de
l'IR LLVM pour le code chaud mis en cache.

### M6c — objets et tableaux (étape 1)

Ajouté au sous-ensemble :

- littéraux `{a: 1, "b c": 2, 3: x, raccourci}` et `[1, 2, 3]` ; accès
  `o.nom`, `o[clé]`, chaînes d'accès ; affectation `o.x = v`, `o.x += v`,
  `o[i]++` ; `length` des tableaux et des chaînes, indexation des chaînes ;
- sémantique d'ECMAScript pour les objets ordinaires et les tableaux :
  `ToPropertyKey` (indices canoniques, `a["01"]` est une propriété nommée,
  `a[-0]` est `a[0]`), trous des tableaux, `typeof`, `===` par identité,
  conversion en primitive (`[1, 2] + 1` donne `"1,21"`, cycles joints en
  chaîne vide), propriétés de primitives ignorées en écriture ;
- erreurs : lire ou écrire une propriété de `undefined` ou `null` lève une
  `TypeError` avec le message de V8, dans le même ordre d'évaluation (le
  membre droit d'une affectation s'exécute avant l'erreur, une affectation
  composée lit d'abord). Sans `try`/`catch`, c'est une erreur
  `ErrorKind::Uncaught` qui arrête le script, comme une exception non
  rattrapée ;
- refusé plutôt qu'approché : les noms hérités des prototypes (`toString`,
  `push`, `__proto__`, relevés avec `Object.getOwnPropertyNames` sur chaque
  prototype), en lecture, en écriture et comme clé littérale, puisqu'ils
  seraient des fonctions ; l'écriture de `length` ; les méthodes, accesseurs,
  clés calculées, trous et étalements dans les littéraux.

Mémoire, selon le modèle décidé plus haut :

- valeur d'exécution (`JsValue`) séparée de la valeur publique (`Value`) :
  un objet ne sort jamais du fil qui exécute le script, et un résultat objet
  est rendu sous forme de texte ;
- chaque objet est compté (`Rc<RefCell<…>>`, caché derrière `ObjectRef` dans
  `src/heap.rs`) et libéré dès sa dernière référence ; la libération d'une
  chaîne d'objets passe par une liste de travail, sans récursion (testé sur une
  chaîne et un emboîtement d'un million de niveaux) ;
- une passe de cycles, après un nombre d'allocations proportionnel aux objets
  vivants, retire de chaque compteur les références venant d'autres objets
  comptés : ce qui reste vient des variables du script ; tout ce qui n'est pas
  atteignable depuis là est un cycle mort, libéré ;
- plafonds contre les scripts hostiles : 4 194 304 éléments par tableau,
  64 Mio par chaîne (le doublement d'une chaîne quarante fois s'arrête net),
  2 millions d'objets vivants par défaut (`Limits::max_objects`, qui lance une
  passe de cycles avant de refuser une allocation), 1 000 niveaux
  d'emboîtement à la conversion en chaîne ;
- une exécution qui échoue libère aussi ses objets : la passe de cycles finale
  tourne sur le chemin d'erreur (`nav_js::live_objects` revient à zéro, testé
  après une `TypeError`, la limite de pas, une construction non prise en
  charge et une chaîne trop longue) ;
- limite connue : `length` et l'indexation d'une chaîne coûtent un temps
  proportionnel à sa longueur (jusqu'à 64 Mio) pour un seul pas du budget,
  qui ne borne donc pas exactement le temps.

Typage : un genre `object` rejoint les primitives. Les règles qui supposaient
des primitives ont été revues : un objet devient une chaîne par `ToPrimitive`,
donc `+` concatène et la comparaison est textuelle quand les deux opérandes
deviennent des chaînes. Les types des propriétés ne sont pas encore suivis :
une lecture de propriété est de type quelconque, et le code qui manipule des
objets reste interprété, avec répartition dynamique. Le suivi des propriétés
par site d'allocation est la suite naturelle.

Vérification :

- 1 477 combinaisons d'opérateurs avec des tableaux et des objets en
  opérandes, calculées par Node.js (`tests/data/gen-object-operators.js`),
  chacune exécutée de trois façons (littéraux, fonction spécialisée, valeurs
  de type quelconque) et par les trois exécutants ;
- clés, membres, rendus et messages d'erreur comparés aux valeurs de Node.js ;
- 300 programmes aléatoires à objets dans les tests, plus 2 000 comparés à
  Node.js hors tests en un seul processus avec la nouvelle commande
  `nav-js batch` (3,4 s) : 2 000 résultats identiques, valeurs et messages
  d'erreur compris, aucun écarté ;
- mémoire : temporaires d'une boucle libérés à mesure (pic de 4 objets sur
  200 000 alloués), 40 001 objets en cycles tous récupérés, aucun objet vivant
  à la fin d'une exécution ;
- mutations : `+` typé comme numérique sur un objet, comparaison numérique
  d'objets, passe de cycles inopérante, récepteur contrôlé avant le membre
  droit : chacune fait échouer au moins un test ;
- ordre de conversion des clés vérifié avec Node.js : après le membre droit
  pour `o[k] = …`, deux fois (lecture puis écriture) pour `o[k] += …` ; le
  second cas était faux, il est corrigé.

Profondeur : une chaîne d'opérateurs (`1+1+…`) imbrique un niveau par
opérateur sans parenthèse ; 500 000 termes faisaient déborder la pile et
planter le processus, défaut présent depuis M6a. Chaque opérateur compte
maintenant dans la limite d'imbrication du parseur (1 000 niveaux), et les
deux interprètes bornent leur récursion totale (8 000 niveaux d'instructions
et d'expressions, tous appels confondus, car profondeur d'expression et
profondeur d'appel se multiplient), sur un fil dont la pile passe à 256 Mio
réservés. Vérifié sans plantage en debug, où les cadres sont les plus gros,
juste sous et au-delà de chaque limite.

Mesures release, médiane de 7 exécutions, comparées à Node.js 24 (V8) sur la
même machine :

| Charge | Référence | `nav-js` | V8, premier lancement | V8, à chaud | Mémoire `nav-js` |
| --- | ---: | ---: | ---: | ---: | --- |
| `objects` (20 000 objets) | 21,7 ms | 25,7 ms | 3,7 ms | 0,9 ms | pic 20 001, aucune fuite |
| `cycles` (20 000 cycles) | 23,2 ms | 25,0 ms | 1,9 ms | 0,012 ms | pic 4 098, 40 000 récupérés, aucune fuite |

L'étape apporte la justesse et une mémoire déterministe, pas la vitesse : le
code à objets est interprété et même un peu plus lent que la référence. V8 est
7 à 13 fois plus rapide au premier lancement, et 29 (`objects`) à 2 000 fois
(`cycles`) à chaud ; à chaud, `cycles` prend 12 µs, ce qui laisse penser que
son analyse d'échappement supprime les allocations, sans que ce soit vérifié. Ce sont les deux leviers suivants : suivre les types
des propriétés (pour typer et compiler ce code), puis déduire à la compilation
les objets qui ne s'échappent pas (la couche 1 du modèle mémoire).

### M6d — fonctions comme valeurs (étape 2)

Ajouté au sous-ensemble :

- fonctions anonymes `function () {}`, nommées `function g() {}` (le nom
  désigne la fonction dans son propre corps), fléchées `(a) => …` et
  `a => …` à corps expression ou bloc, méthodes `{m() {}}`, fonctions
  déclarées dans d'autres fonctions (créées à l'entrée du corps, comme le veut
  le hissage) ;
- appel de n'importe quelle valeur : `f(x)`, `o.m(x)` avec `this` valant `o`,
  `a[0](x)`, `f(1)(2)`, `(function () {})()` ; arguments manquants à
  `undefined`, arguments en trop évalués puis ignorés ;
- fermetures : une fonction lit et modifie les variables des fonctions qui
  l'entourent et celles du script, même déclarées plus loin (lire avant la
  déclaration lève la `ReferenceError` de JavaScript) ; chaque tour d'une
  boucle `for (let …)` a sa propre copie de la variable ;
- `this` : celui de l'appel de méthode, et pour une fonction fléchée celui de
  la fonction qui l'entoure ; `call`, `apply`, `bind` (fonctions liées) et
  `toString` ;
- `typeof f === "function"`, `f.name` (y compris le nom reçu à l'affectation :
  `let f = () => 1` donne `"f"`), `f.length`, propriétés posées sur une
  fonction, conversion en chaîne par le texte source exact (`"" + (x => x)`
  donne `"x => x"`) ;
- mode strict (`"use strict"` en tête du script ou d'une fonction) pour ce qui
  change à ce stade : `this` transmis tel quel, et écrire une propriété d'une
  primitive ou `name`/`length` d'une fonction lève une `TypeError` ;
- erreurs au texte de V8 : `o.m is not a function`, `f(...) is not a
  function`, `o[(a + b)] is not a function`, formes relevées sur Node.js.

Refusé plutôt qu'approché : `this` d'un appel simple hors mode strict (ce
serait l'objet global, que le moteur n'a pas) et `this` primitif hors mode
strict (un objet enveloppe), refusés à l'exécution ; `this` au niveau du
script ; `new`, `prototype`, `arguments`, paramètres par défaut et reste,
`async`, générateurs, accesseurs, fonctions déclarées dans un bloc (règles de
l'annexe B).

Conception :

- la résolution des noms sort du parseur : une passe (`src/resolve.rs`)
  déclare chaque `let`/`const` à l'entrée de son bloc, dans sa zone morte
  temporelle, et décide ce que capturent les fermetures. Le parseur ne fait
  plus que la syntaxe ;
- une variable capturée vit dans une cellule, objet du tas compté comme les
  autres : la fermeture garde ses cellules dans ses éléments, la cellule sa
  valeur. La passe de cycles voit donc toutes les références : dans une
  fonction, `o.f = () => o` forme le cycle objet → fermeture → cellule →
  objet, récupéré. Une cellule neuve est créée à chaque entrée dans sa portée,
  et copiée à chaque tour de `for (let …)` ;
- les variables du niveau supérieur du script utilisées par des fonctions ont
  une cellule pour toute l'exécution. Les fonctions déclarées au niveau
  supérieur ne capturent donc rien et existent une fois par exécution
  (`f === f`, propriétés conservées), et leurs appels directs restent
  spécialisés par types d'arguments et compilés en code natif ;
- un appel par valeur ne connaît pas la fonction appelée : il exécute la
  spécialisation générique de la cible, aux paramètres de type quelconque, et
  rend un type quelconque ; une variable capturée a un type quelconque. C'est
  sûr, pas encore rapide ;
- fonctions intégrées (`src/builtins.rs`) : des objets fonctions comme les
  autres, uniques pour une exécution (`f.call === g.call`). Celles qui
  rappellent une fonction passent par l'interprète courant, comptées et
  limitées comme tout appel. C'est le point d'entrée de l'étape 3 ;
- un genre `function` rejoint les types, puisque `typeof` en dépend et que sa
  conversion en chaîne diffère de celle d'un objet.

Vérification :

- 160 programmes calculés par Node.js (`tests/data/gen-functions.js`) :
  fermetures, boucles, méthodes, `this`, `call`/`apply`/`bind`, noms, textes
  source, mode strict et 40 formes d'appel d'une non-fonction, chacun par les
  trois exécutants ;
- 300 programmes aléatoires à fermetures dans les tests, et 2 000 comparés à
  Node.js hors tests (`tests/data/gen-closure-programs.js`) : 2 000
  identiques. `nav-js batch` exécute maintenant chaque programme de trois
  façons et signale tout désaccord. Les 2 000 programmes à objets de l'étape 1
  restent identiques ;
- mémoire : 20 000 cycles passant par des fermetures récupérés, aucun objet
  vivant à la fin ; des fermetures sans cycle libérées aussitôt (pic de 7
  objets) ; une chaîne de 300 000 fermetures libérée sans récursion ;
  100 000 `bind` empilés appelés sans récursion ;
- piège trouvé : le nom d'une fonction liée (`bound bound … f`), recopié à
  chaque `bind`, rendait 100 000 `bind` quadratiques (74 s en debug) ; il est
  maintenant construit à la lecture (1,8 s) ;
- défaut trouvé à la relecture : une fonction fléchée était lue comme un
  opérande, si bien que `const f = () => {}` suivi d'une ligne `(2)` l'appelait
  et que `a || () => 1` était accepté. Elle est maintenant une expression
  d'affectation entière, comme dans la grammaire ; les programmes générés,
  tous sur une ligne avec des points-virgules, ne pouvaient pas le voir, d'où
  des cas multilignes ajoutés à la table ;
- limite connue : le résultat d'un script est la valeur de sa dernière
  instruction-expression de premier niveau, comme l'annonce l'API, alors que
  l'`eval` de JavaScript compte aussi celles des boucles et des blocs ; les
  programmes de test se terminent par une expression de premier niveau.

Mesures release, médiane de 7 exécutions : le chemin numérique est intact
(`fib` ×101, `numeric-loop` ×30, `collatz` ×31). Nouvelle charge `closures` :
31 ms, ×1,0 par rapport à la référence, 40 000 objets alloués, pic de 7,
aucune fuite.

### M6e — bibliothèque de base (étape 3)

Ajouté, sous forme d'objets fonctions comme ceux du script :

- `Math` : toutes les fonctions et constantes. Celles que la norme définit
  exactement (`round`, `max`, `pow`, `hypot`…) suivent ses cas particuliers au
  bit près ; les transcendantes (`sin`, `exp`, `log`…) sont « approchées par
  l'implémentation » selon la norme et utilisent celles de Rust, qui peuvent
  différer de V8 au dernier bit ;
- chaînes : `slice`, `substring`, `split`, `indexOf`, `includes`,
  `replace`/`replaceAll` (motif chaîne, avec `$&`, `` $` ``, `$'`, `$$` ou une
  fonction), `padStart`, `repeat`, `trim`, `toUpperCase`, `at`, `charCodeAt`,
  `codePointAt`… Les index comptent des unités UTF-16 comme en JavaScript ;
  une moitié de paire de substitution isolée est refusée, car les chaînes du
  moteur sont en UTF-8 ;
- tableaux : `map`, `filter`, `reduce`, `forEach`, `find*`, `some`, `every`,
  `sort`, `push`/`pop`/`shift`/`unshift`, `splice`, `slice`, `concat`,
  `join`, `flat`, `flatMap`, `includes`, `indexOf`, `toSorted`, `with`…,
  `Array.isArray`, `Array.of`, `Array.from`, `Array(n)` ;
- `Object.keys`, `values`, `entries`, `assign`, `fromEntries`,
  `hasOwnProperty` ; nombres : `toFixed`, `toString(base)`, `parseInt`,
  `parseFloat`, `Number.isInteger`… ; `String()`, `Number()`, `Boolean()` ;
- `JSON.parse` (avec `reviver`) et `JSON.stringify` (remplaçant, indentation,
  `toJSON`), avec les messages d'erreur de V8, y compris la description d'une
  structure circulaire ;
- `console.log`, `info`, `warn`, `error` : la sortie suit `util.format` et
  `util.inspect` de Node.js (objets sur une ligne s'ils tiennent en 80
  colonnes, longs tableaux en colonnes, cycles marqués), un format que la
  norme Console laisse à l'hôte. `Program::run_with_output` et
  `nav-js run` la rendent ; `nav-js batch` l'écrit en lignes `log`.

Là où la norme laisse le choix au moteur, l'algorithme est celui de V8 pour
que les résultats soient identiques : chiffres de `toString(base)` et de
`parseInt` au-delà de 2^53, et surtout le tri, porté pas à pas depuis le
TimSort de V8 : avec une comparaison incohérente (`(a, b) => a - b` sur des
types mélangés), l'ordre obtenu et le nombre d'appels de la comparaison sont
ceux de Node.js.

Conception :

- une méthode héritée n'est rangée dans aucun objet prototype : une lecture
  de propriété qui ne trouve rien en propre demande au module `builtins` la
  méthode de ce nom pour ce genre de valeur. `Math`, `JSON` et `console` sont
  des objets dont les membres intégrés sont trouvés de la même façon, si bien
  qu'un script peut les remplacer (`Math.max = …`) et qu'ils ne sont pas
  énumérés ; les prototypes des constructeurs se lisent
  (`Object.prototype.toString.call(x)`) mais ne se modifient pas, puisque
  les valeurs qui en héritent ne verraient pas le changement ;
- les noms globaux sont résolus par la passe de résolution quand aucune
  variable ne les déclare ;
- une fonction intégrée qui reçoit une fonction (`map`, `sort`, `replace`…)
  la rappelle par l'interprète courant, comptée et limitée comme tout appel ;
  elle lit la longueur une fois et chaque élément quand elle l'atteint, comme
  le veut la norme quand le rappel modifie le tableau ;
- un tableau prolongé au-delà de sa fin a des trous, que la plupart des
  méthodes sautent : il est marqué, et ces méthodes le refusent plutôt que de
  visiter les trous comme des `undefined`.

Robustesse face aux scripts hostiles :

- le travail d'une fonction intégrée compte dans la limite de pas, à raison
  d'un pas pour 64 octets ou éléments du receveur, des arguments et du
  résultat, et d'un pas par comparaison de tri ; la recherche de sous-chaîne
  est linéaire (Knuth-Morris-Pratt), sans quoi une seule recherche de 4 Mio
  dans 8 Mio aurait duré des heures ;
- la récursion de `JSON.stringify` et du `reviver` de `JSON.parse`, qui
  peuvent rappeler le script (`toJSON`), partage le budget de profondeur de
  l'interprète : testé en debug avec 400 niveaux de `toJSON` imbriqués sur un
  objet de 1 000 niveaux, l'exécution s'arrête sur une limite ;
- les tailles sont vérifiées avant de construire (`"…".split("")` sur 8 Mio
  s'arrête avant d'allouer 8 millions de chaînes) ;
- les clés d'un tableau à trous (`Object.keys(Array(3))`,
  `hasOwnProperty`, `Object.assign`) sont refusées, puisque la place des trous
  n'est pas suivie.

Défaut trouvé en route, présent depuis l'étape 1 : les clés entières d'un
objet doivent venir d'abord, en ordre croissant (`{b: 1, 1: 2}` énumère `1`
puis `b`) ; elles suivaient l'ordre d'insertion. Corrigé à l'insertion, ce
qui donne l'ordre juste à `Object.keys`, `JSON.stringify` et au rendu.

Vérification :

- 272 programmes calculés par Node.js (`tests/data/gen-library.js`), chacun
  exécuté dans un contexte neuf pour qu'aucun ne modifie les objets intégrés
  du suivant, comparés sur le résultat et sur chaque ligne affichée ;
- 45 tris de 5 à 3 000 éléments, cohérents et incohérents
  (`tests/data/gen-sort.js`) : même ordre et même nombre de comparaisons que
  Node.js ; hors tests, 300 tris identiques aussi ;
- 300 programmes aléatoires dans les tests, et 2 000 comparés à Node.js hors
  tests (`tests/data/gen-library-programs.js`) : 2 000 identiques, sorties de
  `console.log` comprises. Avant le portage du TimSort, 6 différaient, tous
  sur des tris à comparaison incohérente.

Mesures release, médiane de 7 exécutions : nouvelle charge `library`
(5 000 nombres triés, `map`/`filter`/`reduce`, `JSON` aller-retour) en
24 ms, 0,8× la référence ; V8 la fait en 1,8 ms au premier lancement et
1,2 ms à chaud, 14 à 20 fois plus vite. Le code qui appelle la bibliothèque
reste interprété, chaque appel de méthode passant par une recherche de
propriété : c'est le travail de l'étape 7.

### M6f — opérateurs et instructions (étape 4a)

Ajouté :

- opérateurs : `==` et `!=` (conversions de la norme, objets par leur
  primitive), `**` (associatif à droite, refusé après un opérateur unaire sans
  parenthèses comme le veut la grammaire), `&`, `|`, `^`, `~`, `<<`, `>>`,
  `>>>` sur 32 bits, leurs formes composées, `??`, `??=`, `||=`, `&&=` (qui
  n'affectent que si nécessaire), le chaînage optionnel `?.` (accès, index et
  appel, toute la chaîne s'arrêtant au premier `null` ou `undefined`),
  l'opérateur virgule, `void`, `in` (méthodes intégrées comprises :
  `"push" in []`) et `delete` ;
- gabarits `` `a${x}b` `` avec substitutions imbriquées, sauts de ligne
  normalisés comme en JavaScript ; les gabarits étiquetés restent refusés ;
- instructions : `do … while`, `switch` (cases à portée commune, passage d'un
  cas au suivant, `default` à n'importe quelle place), étiquettes avec
  `break` et `continue` étiquetés, vérifiées comme le fait V8 ;
- `var` : remontée en tête de fonction, initialisée à `undefined`, même
  variable qu'un paramètre de même nom, refusée si un `let` de bloc
  l'intercepterait (erreur de syntaxe en JavaScript) ;
- un nom déclaré nulle part lève à l'exécution la `ReferenceError` de
  JavaScript, et `typeof` d'un tel nom donne `"undefined"`. Les globales
  standard ou du navigateur que le moteur n'a pas encore (`Map`, `Promise`,
  `Date`, `window`, `document`, `setTimeout`…) restent refusées, même sous
  `typeof`, pour qu'une détection de fonctionnalité ne prenne jamais en
  silence la mauvaise branche.

Les nouvelles constructions s'appuient sur les anciennes quand la sémantique
est identique : `~x` est `x ^ -1`, un gabarit est une concaténation de
chaînes avec conversion explicite de chaque substitution (qui se compile donc
comme `+` typé), `a ??= b` est `a ?? (a = b)`. Le reste est une instruction ou
une expression des deux interprètes ; le code natif les refuse encore et
reste limité aux boucles simples.

Vérification :

- 207 programmes calculés par Node.js (`tests/data/gen-syntax.js`), dont des
  programmes sur plusieurs lignes, sans points-virgules et avec commentaires ;
- 300 programmes aléatoires dans les tests, et 2 000 comparés à Node.js hors
  tests (`tests/data/gen-syntax-programs.js`), avec une mise en page tirée au
  hasard entre points-virgules, sauts de ligne et commentaires : 1 999
  identiques, erreurs de syntaxe comprises. Le dernier atteint notre limite
  de pas là où V8 atteint sa longueur maximale de chaîne ;
- ce programme a révélé qu'une concaténation de longues chaînes ne coûtait
  qu'un pas : `s += x` répété recopie toute la chaîne à chaque fois, et la
  limite ne protégeait pas. La copie compte maintenant en proportion de sa
  taille. Une représentation en corde, qui rendrait `+=` constant comme dans
  V8, est notée pour l'étape 7 ;
- les quatre comparaisons précédentes restent à zéro écart, `fib` à ×99.

### M6g — prototypes et accesseurs (étapes 4b et 4c)

D'abord une refonte sans changement de comportement (4b) : toute lecture et
toute écriture de propriété, des deux interprètes comme des fonctions
intégrées, passe par une seule fonction qui reçoit l'interprète, et peut donc
rappeler le script. Les cinq comparaisons à Node.js sont restées identiques
avant et après.

Puis (4c) :

- chaque propriété a ses attributs (énumérable, modifiable, supprimable) et
  peut être un accesseur `get`/`set`, appelé avec le bon `this`, y compris
  hérité ;
- chaque objet a un prototype : celui de sa classe par défaut
  (`Object.prototype`, `Array.prototype`…), `null`, ou un objet du script.
  La lecture remonte la chaîne, de façon itérative ; l'écriture crée une
  propriété propre sauf si la chaîne a un accesseur ou une propriété en
  lecture seule ; un cycle est refusé avec le message de V8 ;
- `Object.create`, `getPrototypeOf`, `setPrototypeOf`, `defineProperty`
  (nouvelles propriétés), `getOwnPropertyNames`, `__proto__` en lecture, en
  écriture et dans un littéral, `prototype` des fonctions (créé à la première
  lecture, avec son `constructor`) ;
- littéraux : `get` et `set`, clés calculées `[k]`, et tous les noms, y
  compris ceux hérités comme `toString`, qui étaient refusés : une propriété
  propre masque désormais la méthode héritée, comme en JavaScript ;
- `console.log` montre `[Getter]`, `[Setter]`, `[Object: null prototype]`
  et le nom du constructeur, comme Node.js, sans appeler d'accesseur.

Refusé plutôt qu'approché :

- convertir en primitive un objet dont la chaîne définit son propre
  `toString` ou `valueOf` : la conversion appellerait du code du script,
  alors qu'elle sert à des endroits (jointure de tableaux, clés de tri,
  concaténation typée) qui la supposent pure ; le contrôle est fait en un seul
  point ;
- un nom de fonction calculé à l'exécution (méthode ou fonction anonyme sous
  une clé calculée), redéfinir une propriété existante avec `defineProperty`,
  changer le prototype d'un tableau ou d'une fonction ;
- défaut corrigé, présent depuis l'étape 3 : un membre standard non fourni
  (`Object.freeze`, `console.table`…) valait `undefined`, si bien que
  l'appeler donnait « … is not a function » ; il est maintenant refusé.

Vérification : 116 programmes calculés par Node.js
(`tests/data/gen-prototypes.js`), et les cinq comparaisons précédentes
inchangées. Le modèle plus riche coûte : la charge `objects` passe de 26 à
32 ms, après avoir évité de fabriquer le texte d'une clé numérique et créé
d'un coup les littéraux simples ; à reprendre à l'étape 7.

### M6h — exceptions, `new` et `instanceof` (étape 4d)

- `throw` de n'importe quelle valeur ; `try`, `catch` (avec ou sans
  paramètre), `finally`. La valeur lancée attend dans le tas, sous une clé
  que porte l'erreur Rust qui remonte ; un `catch` la reprend telle quelle.
  Une erreur que lève le moteur (lire une propriété de `null`, un nom non
  déclaré…) devient, au `catch`, un objet d'erreur de la bonne sorte avec le
  message exact de V8.
- Seules ces erreurs-là s'attrapent. Une limite (pas, profondeur, mémoire)
  ou une construction non prise en charge termine le script, et `finally`
  ne s'exécute pas pour elles : un script ne peut ni masquer une limite ni
  continuer après un refus.
- `finally` qui se termine normalement relance l'erreur en cours ; un
  `return`, `break` ou `continue` dans `finally` l'oublie, comme en
  JavaScript. La valeur lancée est tenue à part pendant `finally`, pour
  qu'une exception levée et attrapée à l'intérieur ne la remplace pas.
- `Error`, `TypeError`, `RangeError`, `SyntaxError`, `ReferenceError`,
  `EvalError`, `URIError` : appelées avec ou sans `new`, `message`,
  `cause`, `name`, `stack` (sa première ligne seulement : les lignes
  suivantes de V8 décrivent ses propres fonctions), `toString`, chaîne de
  prototypes et `constructor` comme dans V8, `[object Error]`.
- `new` sur les fonctions du script (pas les fonctions fléchées ni les
  méthodes, refusées avec le message de V8), les fonctions liées, `Object`,
  `Array` et les erreurs ; l'objet hérite du `prototype` de la fonction, et
  un objet renvoyé le remplace. `instanceof` remonte la chaîne, avec les
  messages de V8 pour un membre droit qui n'est pas une fonction.
- Deux erreurs que le résolveur refusait faute de `catch` sont maintenant
  levées à l'exécution, au moment exact où JavaScript les lève : affecter
  une constante (`TypeError`), lire ou écrire une variable avant sa
  déclaration (`ReferenceError`).
- `stack` est, comme dans V8, un accesseur propre à l'erreur dont le texte
  est fait à la première lecture, avec le `name` et le `message` de ce
  moment : `this.name = 'MonErreur'` après `super()` se retrouve dans la
  pile. Le moteur n'en connaît pas les cadres ; la pile s'arrête à une ligne
  `at <anonymous>`.
- `console.log` d'une erreur suit `util.inspect` : la pile, le nom du
  constructeur quand il diffère (`MyErr [Error]: m`), les propriétés que la
  pile ne montre pas, `[cause]`, la pile entre crochets quand elle n'a pas
  de cadres, l'indentation dans un objet. L'oracle ramène les cadres de
  Node.js, qui nomment ses propres fonctions, à cette même ligne.
- `constructor` hérité des prototypes intégrés (`[].constructor === Array`),
  et le nom de constructeur de `console.log` cherché comme Node.js : la
  première fonction de la chaîne dont l'objet hérite du `prototype`.
- L'erreur Rust est mise en boîte : un niveau d'imbrication coûtait 38 Ko
  de pile en compilation de débogage, et le test de récursion profonde
  débordait.

Refusé : `new` sur `String`, `Number`, `Boolean` (objets enveloppes),
`new.target`, la déstructuration du paramètre de `catch`, et afficher une
valeur non attrapée qui définit son propre `toString`.

Vérification : 292 cas calculés par Node.js
(`tests/data/gen-exceptions.js`) ; 250 programmes aléatoires qui lancent,
attrapent et sortent des blocs par tous les sauts
(`gen-exception-programs.js`), et 3 000 de plus hors du dépôt, tous
identiques à Node.js ; des tests de fuite pour les cycles lancés, attrapés,
tenus par `finally` ou remplacés. Les bancs ne bougent pas.

### M6i — classes (étape 4e)

D'abord le protocole de construction, refait comme dans la spécification :
`new` transmet `new.target`, la fonction sur laquelle il a été appelé, à
travers les fonctions liées et jusqu'au constructeur le plus haut, qui
alloue l'objet à partir de `new.target.prototype`. C'est ce qui fait qu'une
classe qui étend `Error` produit une vraie erreur (`[object Error]`, pile)
dont le prototype est celui de la sous-classe.

- `class`, en déclaration (comme `let`, zone morte comprise) et en
  expression, nommée ou non (le nom est déduit de la variable) ; le corps
  est en mode strict. Le nom intérieur à la classe est une constante.
- constructeur, méthodes, accesseurs, membres statiques : non énumérables,
  `prototype` non modifiable, `constructor` sur le prototype ; appeler une
  classe sans `new` lève l'erreur de V8.
- `extends` : une classe, une fonction, `null`, `Error` et ses sortes,
  `Object` ; la classe hérite aussi des membres statiques. Les messages de V8
  pour une valeur qui n'est pas un constructeur, ou dont le `prototype` n'est
  pas un objet.
- constructeur dérivé : `this` est dans une cellule vide jusqu'au retour de
  `super()`, et le lire avant lève l'erreur de V8 ; un second `super()`, un
  retour primitif ou l'absence de `super()` lèvent les erreurs de V8. Le
  constructeur par défaut transmet tous ses arguments, par un paramètre de
  reste interne.
- `super.x` et `super.m()` dans les méthodes, accesseurs, constructeurs,
  champs et membres statiques, y compris depuis une fonction fléchée : la
  recherche part du parent de l'objet « maison » (le prototype, ou la classe
  pour un membre statique), avec `this` comme receveur. L'objet maison est
  retrouvé par une liaison cachée de la portée de la classe, capturée comme
  une variable ordinaire : aucun champ en plus sur les objets.
- champs publics, d'instance et statiques, avec ou sans valeur : une fonction
  cachée par classe les définit sur `this`, avant le corps d'une classe de
  base et juste après le retour de `super()` pour une classe dérivée ; les
  fonctions fléchées des champs voient le `this` de l'instance.
- paramètres de reste (`...r`), nécessaires au constructeur par défaut et
  donc faits dès maintenant ; une fonction qui en a n'est pas appelée
  directement mais par sa spécialisation générique.
- `console.log` : `[class A]`, `[class B extends A]`, `[class (anonymous)]`,
  `A { x: 1 }` ; `getOwnPropertyNames` d'une classe.

Refusé : champs et méthodes privés (`#x`), blocs `static`, noms calculés,
`super` dans une méthode de littéral objet, `super()` dans une fonction
fléchée, `new.target` écrit dans le code, étendre `Array`, `Function`,
`String`, `Number` ou `Boolean`, et, comme avant, convertir un objet dont la
classe définit `toString` : cette dernière limite est désormais la plus
visible, et sera levée dans une sous-étape à part avant l'étape 6.

Vérification : 231 cas calculés par Node.js (`tests/data/gen-classes.js`) ;
200 hiérarchies de classes aléatoires dans le dépôt
(`gen-class-programs.js`) et 3 000 de plus hors du dépôt, identiques à
Node.js ; tests de fuite (cycles entre classe et prototype, exceptions avant
`super()` et dans un champ, erreurs de sous-classe non attrapées).

### M6j — déstructuration, étalement, paramètres par défaut, `for…of` (étape 4f)

L'analyseur réécrit ces constructions en code que le reste du compilateur
connaît déjà, avec des variables cachées (`%t…`, déclarées par `var` en tête
de la fonction) et une seule nouvelle sorte de nœud, `Intrinsic`, une
opération du moteur partagée par les deux interprètes : itérer une valeur,
refuser `null` dans un motif objet, copier les propriétés restantes, lister
les clés de `for…in`, construire une liste d'arguments, appeler avec une
liste. Le résolveur, l'inférence et les interprètes ne voient donc presque
rien de neuf.

- motifs de tableau et d'objet dans `let`, `const`, `var`, les paramètres,
  `catch`, les têtes de `for…of` et `for…in`, et les affectations
  (`[a, b] = [b, a]`, lues d'abord comme littéraux puis reprises comme
  motifs) : trous, valeurs par défaut (évaluées une fois, seulement pour
  `undefined`), éléments et propriétés de reste, clés calculées, motifs
  imbriqués, dans l'ordre d'évaluation de JavaScript ;
- un tableau s'itère par index tant que sa longueur le permet, comme son
  itérateur : une boucle voit les éléments ajoutés pendant qu'elle tourne ;
  une chaîne donne ses points de code ;
- étalement dans les littéraux de tableau et d'objet, les appels, `new` et
  `super(...)` ; les messages de V8, qui changent selon l'endroit
  (« x is not iterable », « Spread syntax requires… », `.for`, `.catch`) ;
- paramètres par défaut et paramètres en motif ; `length` comme en
  JavaScript ;
- `for…of` et `for…in` deviennent une boucle `for` sur une liste ; `for…in`
  visite les clés énumérables de l'objet puis de ses prototypes, une seule
  fois, masquées par une propriété propre même non énumérable, et saute une
  clé supprimée avant son tour.

Refusé plutôt qu'approché : JavaScript donne aux paramètres par défaut une
portée à part ; le moteur les évalue au début du corps. Les seuls programmes
où cela se voit sont refusés : une valeur par défaut qui lit un paramètre
suivant, son propre paramètre ou une variable du corps, et un corps qui
redéclare un paramètre par `var` ou `function`. Aussi refusés : une tête de
`for` dont la valeur lit la variable de la boucle, l'étalement dans une
chaîne optionnelle ou dans un appel `super.m(...)`, et, comme avant, les trous
des littéraux de tableau et `arguments`. Itérer une `Map` ou un `Set` attend
la fusion de leur travail.

Vérification : 256 cas calculés par Node.js
(`tests/data/gen-destructuring.js`) ; 200 programmes aléatoires dans le dépôt
(`gen-destructuring-programs.js`) et 3 000 de plus hors du dépôt, identiques
à Node.js ; tests de fuite (cycles à travers les restes, l'étalement et les
boucles, échec au milieu d'une déstructuration).

Écart connu, documenté plutôt que caché : quand une déstructuration
imbriquée échoue, V8 rédige son message d'après la façon dont son
« imprimeur d'appels » réécrit le code source, avec des heuristiques propres
(`let [a] = 5` donne « 5 is not iterable », la même valeur par défaut dans un
motif imbriqué « number 5 is not iterable (…) »). Le moteur reproduit les
formes courantes, que le tableau vérifie mot pour mot ; pour les autres, le
type de l'erreur est le même mais le texte peut différer. Les programmes
aléatoires comparent donc le type des erreurs attrapées.

### M6k — conversions par le `toString` et le `valueOf` du script

Jusqu'ici, convertir un objet dont la chaîne définit `toString` ou
`valueOf` était refusé, pour que les conversions restent du code pur. Avec
les classes, c'était le refus le plus visible. Les conversions pures
restent telles quelles et refusent toujours ; de nouvelles conversions,
dans `builtins/convert.rs`, passent d'abord par l'interprète quand la valeur
est un tel objet (ou un tableau qui en contient) : `ToPrimitive` appelle
`valueOf` puis `toString` (`toString` d'abord pour une chaîne), le premier
qui donne une primitive, comme JavaScript.

Elles sont branchées là où les objets se convertissent le plus souvent :
`+`, l'arithmétique, les comparaisons, `==`, les gabarits, `++`, les
affectations composées, les clés calculées (`o[obj]`, `obj in o`),
`String()`, `Number()`, `join` et `toString` des tableaux, à travers les
cycles. L'ordre des appels est celui de JavaScript (opérande gauche, puis
droite). Un endroit qui n'y passe pas encore (un argument de `Math.max`,
le tri par défaut…) refuse toujours la conversion plutôt que de donner un
autre résultat.

L'inférence de types change en conséquence : un objet peut devenir un
nombre comme une chaîne, donc `objet + x` n'est plus compilé en
concaténation mais en addition dynamique, et deux objets ne se comparent
plus comme des chaînes.

Vérification : 81 cas calculés par Node.js
(`tests/data/gen-user-conversions.js`), dont l'ordre des appels et les
erreurs ; les huit comparaisons précédentes inchangées.

### M6l — promesses et microtâches (étape 5, première moitié)

Première moitié de l'étape 5 : les promesses et leur file de tâches, sur
lesquelles `async`/`await` viendra s'appuyer (voir l'API interne plus bas).

- `new Promise(exécuteur)` : `new` obligatoire, exécuteur appelé tout de
  suite avec ses deux fonctions de résolution, qui partagent un drapeau
  « déjà résolue » ; une exception de l'exécuteur rejette la promesse. Les
  messages sont ceux de V8 (`Promise constructor cannot be invoked without
  'new'`, `Promise resolver #<Object> is not a function`), le receveur nommé
  comme V8 le nomme sans exécuter de code : `#<Object>`, `[object Array]`,
  le texte source d'une fonction, celui d'une erreur.
- `then`, `catch` (générique : il appelle le `then` de n'importe quel
  objet), `finally` avec son passage exact de la valeur ou de la raison (un
  rappel qui rend une promesse la fait attendre, un rappel qui lève remplace
  la raison) ; `Promise.resolve`, `reject`, `all`, `allSettled`, `any`,
  `race`, `withResolvers` et `try` (présent dans Node 24, donc fourni plutôt
  que laissé à `undefined`) ; `AggregateError`, avec `errors` et le message
  `All promises were rejected` ; `queueMicrotask`.
- Ordre des tâches de la norme, celui de V8 : une `PromiseReactionJob` par
  réaction, dans l'ordre d'inscription ; une `PromiseResolveThenableJob`
  pour un objet doté d'un `then`, si bien que résoudre avec une promesse
  coûte deux tâches de plus qu'avec une valeur ; `Promise.resolve(p)` rend
  `p` quand `p.constructor === Promise` ; se résoudre avec soi-même rejette
  avec `TypeError: Chaining cycle detected for promise #<Promise>` ; les
  lectures observables (`then`, `constructor`, `Promise.resolve` dans les
  combinateurs) passent par l'interprète, accesseurs compris.
- Les combinateurs parcourent les tableaux, relus à chaque pas comme le fait
  l'itérateur de tableau, et les chaînes, par point de code. Une valeur que
  la norme ne sait pas itérer donne la `TypeError` exacte de V8 (`number 5
  is not iterable (cannot read property Symbol(Symbol.iterator))`), en
  rejet et non en exception, comme le veut la norme.
- `console.log` suit Node.js : `Promise { 1 }`, `Promise { <pending> }`,
  `Promise { <rejected> … }` (une erreur sur plusieurs lignes, indentée),
  propriétés propres après l'état, `[Promise]` au-delà de la profondeur,
  préfixe `[Promise: null prototype]` ou nom d'un autre constructeur,
  `Object [Promise] {}` pour `Promise.prototype`, et `[errors]` caché d'une
  `AggregateError`. `Object.prototype.toString` donne `[object Promise]`.

Conception :

- une promesse est un objet `Internal::Promise` dont les éléments tiennent
  l'état, le résultat, des drapeaux (déjà résolue, `[[PromiseIsHandled]]`),
  la clé de son rejet tant qu'aucun gestionnaire ne l'a pris, puis trois
  valeurs par réaction (rappel de succès, rappel d'échec, promesse dérivée) :
  le comptage de références et la passe de cycles voient tout ;
- les fonctions que la norme crée avec un état caché (fonctions de
  résolution, rappels de `finally`, fonctions d'élément des combinateurs)
  sont des fonctions liées, sans nom, sur une fonction intégrée cachée :
  l'état voyage comme `this` lié, qu'aucun script ne peut atteindre, et les
  interprètes les appellent comme toute fonction liée, sans changement.
  Leur `name`, `length`, texte source, `new` et `instanceof` sont ceux de
  V8 ;
- la file (`Microtasks`, dans `src/builtins/promise.rs`) vit dans le tas
  du fil d'exécution, racine abandonnée par `drop_builtins`, avec les
  raisons des rejets non pris ; une exécution qui échoue ne laisse donc
  rien derrière elle ;
- les deux interprètes la vident (`run_jobs`) une fois le code de premier
  niveau terminé, juste avant `settle` et `end_run` : une ligne chacun.
  Chaque tâche coûte un pas, si bien qu'une boucle de tâches sans fin, même
  sans fonction du script (`p = p.then()` répété), finit sur la limite de
  pas. La valeur de l'exécution reste celle du code de premier niveau.

Fin d'exécution, choisie pour suivre `node` (défaut de Node 24 :
`--unhandled-rejections=throw`), testable et peu surprenante pour qui lit la
console d'un navigateur :

1. une exception au premier niveau termine l'exécution ; les tâches en
   attente ne s'exécutent pas, comme dans `node` ;
2. une exception qui s'échappe d'un rappel de `queueMicrotask` termine
   l'exécution aussitôt avec cette erreur : `node` s'arrête là, un
   navigateur la signalerait puis continuerait, ce que le moteur, qui rend
   un seul résultat, ne peut pas montrer ;
3. une fois la file vide, s'il reste des promesses rejetées sans
   gestionnaire, l'exécution échoue avec la raison de la première rejetée,
   en `ErrorKind::Uncaught` et décrite comme une exception non rattrapée
   (`TypeError: …`) : c'est le « Uncaught (in promise) » de la console d'un
   navigateur. Un gestionnaire ajouté plus tard, mais avant que la file ne
   se vide, compte, comme dans `node` et les navigateurs, qui ne signalent
   qu'après le point de contrôle des microtâches.

Piles : V8 ne donne aucun cadre à l'`AggregateError` de `Promise.any`, et
une erreur que fait une tâche sans fonction du script en cours (le cycle
d'une promesse résolue avec elle-même par sa propre réaction) n'en a pas
dans `node` : le moteur fait de même, ce que `console.log` montre entre
crochets.

Refusé plutôt qu'approché :

- les sous-classes et les constructeurs d'espèce : `Promise.resolve.call(F)`
  avec un autre constructeur, un `constructor` qui hérite de
  `Promise[Symbol.species]` ; ils exécuteraient un constructeur du script
  pour chaque promesse dérivée. Les classes arrivant en parallèle, c'est le
  point à reprendre ;
- `queueMicrotask` appelé avec autre chose qu'une fonction, et
  `new queueMicrotask` : Node.js et les navigateurs ne lèvent pas la même
  erreur ; le texte source de `queueMicrotask` est celui d'une fonction
  native, comme dans un navigateur ;
- itérer un objet qui hérite d'un tableau ou de `String.prototype` : V8 le
  parcourrait comme un array-like ; refusé tant que le moteur n'a pas
  `Symbol.iterator`. Depuis M6p, les combinateurs parcourent aussi les maps,
  les sets et les objets itérateurs. Un objet dont la chaîne ne peut rien
  rendre itérable lève l'erreur exacte de V8.

Vérification :

- l'oracle `tests/data/gen-promises.js` exécute chaque cas dans un royaume
  neuf créé avec `vm.createContext(…, { microtaskMode: 'afterEvaluate' })` :
  le royaume vide sa propre file juste après le script, si bien que chaque
  ligne écrite par une tâche est capturée. Les rejets non pris remontent au
  processus principal par son crochet `unhandledRejection`. Un royaume n'a
  pas de `queueMicrotask` : l'oracle en installe un qui place une tâche dans
  la file du royaume, au même rang que celui de Node.js, et dont l'exception
  arrête l'enregistrement. `Error.prepareStackTrace`, dans le royaume, ôte
  les cadres de Node.js et de l'oracle, qu'un processus `node` n'aurait pas ;
- 368 cas, surtout d'ordre : journaux entrelacés de chaînes `then`
  imbriquées, thenables (accesseurs, double résolution, exception après
  résolution), `finally`, combinateurs, `queueMicrotask` mêlé aux tâches de
  promesses, rejets traités tard ou jamais, affichages ;
- 300 graphes de promesses aléatoires dont les rappels écrivent
  (`tests/data/gen-promise-programs.js`) dans le dépôt, et 15 000 de plus
  hors du dépôt, comparés avec `nav-js batch` : tous identiques à Node.js ;
- l'oracle lui-même est vérifié : en mode `check`, le générateur exécute
  aussi chaque programme dans son propre processus `node`, avec le vrai
  `queueMicrotask` et la vraie fin d'exécution ; 300 programmes, aucun
  écart ;
- mémoire (`tests/leaks.rs`) : promesse dont la réaction capture la
  promesse, promesses jamais résolues avec des réactions en attente,
  fonctions de résolution tenues par leur promesse, combinateurs,
  thenables, tâches en file quand le script lève, quand une microtâche lève
  ou à la limite de pas, rejets jamais pris : aucun objet vivant après
  chaque exécution. Retirer l'abandon de la file dans `drop_builtins` fait
  échouer ces tests.

Défauts trouvés en route, présents avant : `console.log` montrait `[Array]`
ou `[Object]` pour un tableau ou un objet vide au-delà de la profondeur 2,
où Node.js montre `[]` et `{}` (quatre des 5 000 premiers programmes
aléatoires) ; le rendu d'un résultat montrait les éléments internes d'un
objet qui n'est pas un tableau (la pile d'une erreur lue). Corrigés.

API interne pour `await`, dans `crate::builtins::promise` :

- `new_promise() -> Result<ObjectRef, Error>` : une promesse en attente,
  celle d'une fonction `async` ;
- `resolve(invoke, &promise, valeur)` et `reject(&promise, raison)` : ce que
  font ses propres fonctions de résolution (sans effet une fois résolue ;
  un thenable est suivi, deux tâches de plus) ;
- `promise_resolve(invoke, valeur) -> Result<ObjectRef, Error>` :
  `PromiseResolve(%Promise%, valeur)`, qui lit `constructor` ;
- `perform_then(&promise, Handler, Handler, Option<&ObjectRef>)` :
  `PerformPromiseThen`, avec `Handler::Function(valeur)` (une fonction ou
  rien) ou `Handler::Continuation(id)` ; une continuation est rangée comme
  un nombre dans la réaction, sans allocation ;
- `Invoke::resume(&mut self, id, valeur, rejetée) -> Result<JsValue, Error>`,
  que la tâche appelle pour une continuation ; l'implémentation par défaut
  rend une erreur interne, chaque interprète la remplacera. Ce qu'elle rend
  ou lève règle la promesse dérivée, s'il y en a une ;
- `settled(&objet) -> Option<Settled>` : l'état d'une promesse.

`await v` s'écrit alors `let p = promise_resolve(invoke, v)?;
perform_then(&p, Handler::Continuation(id), Handler::Continuation(id),
None)?;` puis la suspension : une tâche pour une promesse native, trois pour
un thenable, comme V8. Les identifiants restent sous 2^53 ; les cadres
suspendus que l'interprète garde sont des racines, à abandonner en fin
d'exécution comme la file.

Mesures release, médiane de 7 exécutions, binaires d'avant et d'après
lancés en alternance trois fois sur la même machine : les onze charges
existantes ne bougent pas au-delà du bruit (de −6 % à +3 %, ±2 % le plus
souvent ; `fib` natif 0,454 → 0,457 ms). Nouvelle charge `promises`
(10 000 `then` en chaîne, 5 000 promesses construites puis réunies par
`Promise.all`, environ 20 000 tâches) : 66 ms pour la référence, 67 ms typé,
70 ms avec le code natif, 70 000 objets alloués, pic 45 027, aucune fuite ;
V8 la fait en 9,8 ms au premier lancement et 5,8 ms à chaud.

### M6m — Map et Set

Ajouté :

- `Map` et `Set`, à appeler avec `new` (sinon `Constructor Map requires
  'new'`), sans argument, avec `undefined`, `null` ou un des itérables du
  moteur : tableau (relu à chaque pas comme le fait son itérateur, longueur
  comprise), chaîne (par points de code), map ou set. Une entrée de `Map`
  qui n'est pas un objet lève `Iterator value x is not an entry object` ;
  ses clés `0` et `1` passent par la lecture ordinaire, accesseurs compris.
  Toute autre valeur lève le message de V8 (`object is not iterable (cannot
  read property Symbol(Symbol.iterator))`, `number 5 is not iterable…`) :
  les scripts ne pouvant pas encore définir `Symbol.iterator`, il est exact ;
- `get`, `set` (qui rend la map, pour enchaîner), `add`, `has`, `delete`,
  `clear`, l'accesseur `size` des prototypes (l'affecter échoue en silence,
  ou lève en mode strict, comme pour tout accesseur sans `set`),
  `forEach(callback, thisArg)`, `Map.groupBy`, et les méthodes ES2025 des
  ensembles (`union`, `intersection`, `difference`, `symmetricDifference`,
  `isSubsetOf`, `isSupersetOf`, `isDisjointFrom`) quand l'argument est une
  vraie map ou un vrai set. Elles suivent la spécification pas à pas : le
  côté parcouru, donc l'ordre du résultat, dépend des tailles, et les
  erreurs de `GetSetRecord` (`argument must be an object`, `The .size
  property is NaN`, `'-1' is an invalid size`, `string "has" is not a
  function`) sont celles de V8 pour tout argument ;
- clés comparées par SameValueZero (NaN égale NaN, la clé `-0` rangée comme
  `+0`, une valeur `-0` gardée telle quelle), ordre d'insertion ; une clé
  redéfinie garde sa place, supprimée puis remise elle passe à la fin ;
- `forEach` vivant comme dans V8 : les entrées ajoutées pendant la boucle
  sont visitées, les supprimées sautées, `clear` termine la boucle sauf si
  des entrées arrivent ensuite, appels imbriqués sur la même map compris ;
- une méthode appelée sur un autre receveur lève `Method
  Map.prototype.get called on incompatible receiver #<Object>` (`Method get
  Map.prototype.size…` pour l'accesseur), le receveur décrit comme V8 le
  fait sans effet de bord (`NoSideEffectsToString` : `#<Constructeur>`,
  `[object Array]`, source d'une fonction, texte d'une erreur…). Le même
  texte sert maintenant aux messages d'écriture et de suppression visant une
  map (`Cannot set property size of #<Map> which has only a getter`) ;
- `console.log` comme Node 24, d'après `formatMap`, `formatSet` et
  `getPrefix` de `util.inspect` : `Map(2) { 'a' => 1, 'b' => { x: 1 } }`,
  `Set(0) {}`, cent entrées au plus, propriétés propres après les entrées,
  `[Map]` au-delà de la profondeur (mais `Map(0) {}` vide), `<ref *1>` et
  `[Circular *1]`, coupure à 80 colonnes, vérifiée caractère par caractère
  autour de la limite, au premier niveau, imbriquée et avec `<ref *1>` ;
  `Object [Map] {}` pour le prototype. `String(map)` et
  `Object.prototype.toString` donnent `[object Map]`, `JSON.stringify(map)`
  `{}` ;
- le rendu du résultat d'un script ne montre les éléments internes que
  d'un tableau : une map rendue ne montre que ses propriétés, comme le fait
  Node, et une erreur dont la pile a été lue ne montre plus sa pile.

Refusé plutôt qu'approché :

- ce qui demande des itérateurs du script : un objet qui hérite de
  l'itérateur d'un tableau ou d'une chaîne (`new Set(Object.create([1, 2]))`,
  `new Set(Array.prototype)`), et les méthodes des ensembles avec un objet
  « set-like » qui n'est ni une map ni un set, ou dont `has` et `keys` ne
  sont pas les siens : il faudrait appeler son `keys`, puis le `next` de ce
  qu'il rend. `keys()`, `values()`, `entries()`, `for…of`, l'étalement et
  `Array.from` d'une map ou d'un set sont venus ensuite (voir plus bas et
  M6p) ;
- changer le prototype d'une map ou d'un set, ou faire hériter un autre
  objet de `Map.prototype`, `Set.prototype` ou d'une map
  (`Object.create(Map.prototype)`, `F.prototype = Set.prototype`) : le tag
  de `Object.prototype.toString` vient de `Symbol.toStringTag`, que le
  moteur n'a pas encore, et serait faux. Les classes qui héritent de `Map`
  tombent aussi sous ce refus tant que leur construction n'est pas écrite ;
- `console.log('%s', map)`, `'%j'` et `'%o'` : Node inspecte avec une
  profondeur nulle pour `%s`, passe par JSON pour `%j` et montre les
  propriétés cachées sur quatre niveaux pour `%o`, ce que le formateur ne
  fait pas encore, pour aucun objet ;
- `WeakMap`, `WeakSet` et `WeakRef` restent des globales refusées.

Où vivent les entrées et l'index :

- les entrées sont dans les `elements` de l'objet (`Class::Internal`), une
  clé et une valeur par entrée pour une map, une clé pour un set : le
  comptage de références et la passe de cycles les voient comme toute
  valeur, si bien qu'une map qui se contient, ou dont une valeur tient la
  map par sa clé, est récupérée. Une entrée supprimée laisse une pierre
  tombale dont les valeurs deviennent `undefined`, ce qui libère aussitôt
  ce qu'elles tenaient ;
- l'index de hachage (`KeyIndex`, dans `src/builtins/collection.rs`) est un
  nouveau champ `index: Option<Box<KeyIndex>>` de `JsObject`, `None` sauf
  pour une map ou un set. Il associe chaque clé à la place de son entrée :
  un nombre par ses bits une fois `-0` et NaN rendus canoniques, une chaîne
  par son contenu, un objet par son adresse. Il garde aussi l'état des
  places (entrée ou pierre tombale) et la position des parcours en cours.
  Il ne contient aucune `JsValue` : la passe de cycles n'a rien à y voir.
  L'adresse d'une clé objet est retirée de l'index au moment même où son
  entrée est supprimée, tant que l'entrée tient encore l'objet : une
  adresse réutilisée ne peut donc pas y être confondue ;
- un champ plutôt qu'une table à part indexée par l'identité de l'objet :
  un objet libéré par la liste de travail sort de son `Rc` (`into_inner`)
  avant d'être détruit, son adresse change, et une table à part ne saurait
  plus quelle entrée retirer ; garder un `Weak` dans la table empêcherait la
  réutilisation de l'adresse mais garderait l'index d'une map morte jusqu'à
  un nettoyage ultérieur, ce qui n'est plus une libération déterministe. Le
  champ, lui, est libéré avec l'objet par tous les chemins (destruction
  ordinaire, liste de travail, passe de cycles) sans code de plus ;
- coût : 8 octets par objet. Mesuré seul avant le reste, en alternant
  trois fois le binaire sans champ et celui avec (médiane de 9
  exécutions) : `objects` 32,3, 33,9, 38,7 ms contre 32,5, 35,5, 34,7 ms
  (interprète typé), `cycles` et `closures` de même, différences dans le
  bruit de la machine ;
- compactage : les pierres tombales sont retirées dès qu'elles sont au
  moins 8 et plus nombreuses que les entrées, ce qui coûte en moyenne une
  constante par suppression. Un parcours en cours (`forEach`, `Map.groupBy`
  ou un constructeur qui lit une map ou un set) inscrit sa position dans
  l'index ; le compactage la recule du nombre de pierres tombales qui la
  précèdent, comme V8 fait passer ses itérateurs à la table qu'il
  reconstruit, et `clear` la remet à zéro. Le compactage n'est donc jamais
  observable et se fait aussi pendant une boucle, ce qui borne la mémoire
  d'une boucle qui supprime et ajoute sans fin. Un parcours rend sa
  position en se terminant, même par une exception.

Robustesse : 4 194 304 entrées au plus par map ou set, comme les éléments
d'un tableau (`ErrorKind::Limit` : V8 en accepte davantage) ; un
constructeur, `forEach`, `Map.groupBy`, les méthodes des ensembles et
`clear` comptent leurs entrées dans la limite de pas (un pas pour 64, en
plus des appels du rappel), par lots, puisqu'une entrée comptée seule
serait arrondie à zéro pas. `console.log` ne copie que les cent entrées
qu'il montre, et compte les places qu'il parcourt pour les trouver,
pierres tombales comprises.

Vérification :

- 402 cas calculés par Node.js (`tests/data/gen-collections.js`), chacun
  dans un contexte neuf et par les trois exécutants : construction et ses
  erreurs, SameValueZero, ordre, `forEach` qui ajoute, supprime en avant et
  en arrière, vide ou s'imbrique, `Map.groupBy` sur un tableau modifié
  pendant le parcours, méthodes des ensembles dans les deux branches de
  taille et avec une map en argument, conversions, 46 erreurs de receveur
  incompatible, 88 `console.log` (dont 37 qui balaient la largeur de
  coupure) ;
- 300 programmes aléatoires dans les tests
  (`tests/data/gen-collection-programs.js`) : `set`, `add`, `delete`,
  `get`, `has`, `clear` et boucles `forEach` jusqu'à trois niveaux qui
  modifient la collection parcourue (ajout, suppression en avant et en
  arrière, suppression puis remise de la clé courante, `clear`, boucle
  imbriquée), avec des séries d'ajouts et de suppressions assez longues
  pour compacter pendant les boucles ; 5 000 de plus hors du dépôt avec
  `nav-js batch` : 5 000 identiques à Node.js, sorties de `console.log`
  comprises. Une instrumentation temporaire a compté environ 10 000
  compactages faits pendant un parcours sur ces 5 000 programmes. Ne pas
  reculer les positions au compactage fait différer 34 des 300 programmes
  du dépôt ; ne pas les remettre à zéro sur `clear` fait échouer trois des
  six tests ;
- un premier générateur imbriquait quatre boucles : Node.js les finissait,
  le moteur atteignait sa limite de 100 millions de pas (quatre programmes
  sur 300). Ce n'était pas un défaut, la profondeur est maintenant bornée ;
- mémoire (`tests/leaks.rs`) : map qui se contient, set qui se contient,
  cycle clé-valeur, maps dans des fermetures, exception lancée par un
  rappel de `forEach`, `Map.groupBy` dont les groupes tiennent la source,
  méthodes des ensembles sur des sets cycliques, et quatre exécutions qui
  échouent sur des cycles (`TypeError`, limite de pas pendant un `forEach`
  puis pendant des copies, refus d'un itérateur) : aucun objet vivant
  après chacune ;
- limites : `forEach` sans fin (qui supprime et ajoute, ou vide et ajoute),
  copies, `Map.groupBy` et `union` répétés s'arrêtent sur la limite de pas ;
  la taille maximale est testée en compilation optimisée seulement, trop
  lente en debug ;
- le compte au pas par pas était faux au premier essai : un `charge(1)`
  par entrée valait zéro pas, et une boucle de copies de sets ne
  s'arrêtait pas. Les entrées sont maintenant comptées par lots de 64.

Mesures release, médiane de 7 exécutions : les charges existantes ne
bougent pas au-delà du bruit (trois tours alternés avec le binaire
d'avant). Nouvelle charge `collections` (20 000 `set` sur 5 000 clés
chaînes, 20 000 `has`, `get` et `delete`, puis un `forEach` qui remplit un
`Set`) : 61,5 ms, ×1,0 par rapport à la référence, 16 objets alloués,
aucune fuite ; V8 la fait en 6,8 ms au premier lancement et 5,5 ms à chaud,
neuf à onze fois plus vite. Une opération sur une map coûte environ une
microseconde, comme une écriture de propriété : c'est l'interprète, pas
l'index, qui domine.

Itération (après la fusion) : `for…of` parcourt un itérateur caché, qui lit
un tableau par indice tant que sa longueur le permet, une chaîne par points
de code, une `Map` ou un `Set` par un curseur que la table garde à jour
quand des entrées partent ou que la table se compacte : les entrées ajoutées
pendant la boucle sont visitées, comme dans V8. L'étalement, la
déstructuration et `Array.from` prennent d'un coup ce que l'itérateur
donnerait. 55 cas calculés par Node.js (`tests/data/gen-iteration.js`).
Depuis M6p, `keys()`, `values()` et `entries()` rendent des objets
itérateurs, et l'itérateur caché de `for…of` en est un : c'est sa mort,
quelle que soit la sortie de la boucle, abandon d'une fonction `async`
suspendue compris, qui rend le curseur.

### M6n — `async` et `await` (étape 5, seconde moitié)

Une fonction qui attend doit s'arrêter au milieu de son corps et reprendre
plus tard, depuis la file des microtâches. Plutôt que de réécrire le corps en
machine à états, ce qui obligerait à refaire la portée des blocs, la zone
morte, les copies par itération et `finally`, les deux interprètes savent
reprendre un cadre :

1. l'analyseur ramène chaque `await` au niveau d'une instruction
   (`Stmt::Await`), en rangeant dans des variables cachées les valeurs déjà
   calculées, dans l'ordre de JavaScript : opérandes à gauche, receveur et
   méthode d'un appel (relus une fois), conditions de `&&`, `||`, `??` et
   `?:` devenues des `if`, `while (await c)` testé en tête du corps ;
2. à un `await`, l'exécution remonte un `Flow::Suspend` qui note à chaque
   niveau l'indice de l'instruction ou de la partie (branche, corps de
   boucle, cas, bloc `try` ou `catch`) qui le contient ;
3. le cadre (ses emplacements, la fonction, sa promesse, ce chemin) est
   rangé dans un tableau caché, état d'une fonction liée cachée qui sert de
   réaction à la promesse attendue : le comptage de références le libère
   avec elle, et un `await` abandonné ne garde rien jusqu'à la fin de
   l'exécution ;
4. à la reprise, l'interprète redescend le chemin avec le même cadre, sans
   réévaluer ni condition ni initialisation de boucle, et donne la valeur au
   `await`, ou y lève la raison du rejet, où un `try` l'attrape normalement.

Une fonction `async` rend une promesse : résolue par son `return`, rejetée
par ce qu'elle lève, y compris avant son premier `await`. `await` passe par
`PromiseResolve` puis une réaction : un tick pour une promesse du moteur,
trois pour un objet `then`, comme dans V8. Déclarations, expressions,
fonctions fléchées, méthodes d'objet et de classe, statiques ; `new` d'une
fonction `async` lève l'erreur de V8, qui n'a pas de `prototype` ;
`console.log` montre `[AsyncFunction: f]`.

Refusé : `await` dans un bloc `finally` (il faudrait ranger le résultat en
attente avec le cadre), dans la condition d'un `do…while`, l'incrément d'un
`for`, le test d'un `case` ou une chaîne optionnelle ; `for await` et les
générateurs, y compris asynchrones. `await` hors d'une fonction `async`
reste un nom, refusé, sauf suivi d'une valeur, où c'est l'erreur de
syntaxe de V8.

Vérification : 104 cas calculés par Node.js (`tests/data/gen-async.js`),
dont l'ordre des ticks entre fonctions et chaînes de promesses ; 200
programmes aléatoires dans le dépôt (`gen-async-programs.js`) et 3 000 de
plus hors du dépôt, identiques à Node.js ; tests de fuite, dont 20 000
attentes abandonnées dans une limite de 2 000 objets. Le banc d'essai
fabrique sa console dans le royaume : une fonction de l'hôte comme réaction
passe par la file de l'hôte, après celle du royaume, et faussait l'ordre.
### M6o — expressions régulières (étape 3, bibliothèque)

Écrites par un agent en parallèle, puis fusionnées ; les littéraux sont
venus après la fusion. Le lexer décide si un `/` commence une expression
régulière ou divise d'après le jeton précédent, et pour `)` et `}` d'après
ce qu'ils ferment : la tête d'un `if`, `while`, `for` ou `with`, un bloc
plutôt qu'un littéral objet. Le motif et les drapeaux sont vérifiés à
l'analyse, avec les messages de V8 pour ces erreurs précoces, et chaque
évaluation d'un littéral fait un nouvel objet, par un `Intrinsic`. 111 cas
calculés par Node.js (`tests/data/gen-regexp-literals.js`), dont les places
où un `/` divise ou commence un littéral.


Un moteur d'expressions régulières écrit pour `nav-js`, sans crate de regex,
dans `src/regexp/` :

- `parse.rs` suit pas à pas le `regexp-parser.cc` de V8 plutôt que la
  grammaire de la norme, pour accepter exactement les mêmes motifs (syntaxe
  d'ECMAScript 2025 et annexe B hors `u` : échappements d'identité, octaux,
  `\c` hors lettre, `{` littéral, lookaheads quantifiables, `\k` sans groupe
  nommé) et lever la même première erreur avec le même texte
  (`Invalid regular expression: /(/: Unterminated group`). Il comprend les
  modificateurs `(?i:…)`, `(?-s:…)` et les groupes nommés en double dans des
  alternatives différentes, avec la règle exacte de V8 pour les accepter.
  Comme V8, il garde les groupes en cours sur une pile au lieu de récurser.
  Il reproduit aussi un écart de V8 : V8 ne restaure pas ses drapeaux quand
  un groupe se ferme, si bien qu'avec `u`, `\w` et `\W` sont construits avec
  le `i` du dernier groupe ouvert (`(?i:)\w` accepte `ſ`) ; le repli sur la
  casse reste celui du groupe ;
- `compile.rs` produit les instructions d'un automate à retour arrière. Un
  quantificateur devient une boucle à compteur, jamais des copies de son
  corps (`a{1000000}` reste petit), qui suit le `RepeatMatcher` de la norme :
  chaque tour remet à zéro les groupes qu'il contient, et un tour au-delà du
  minimum qui ne consomme rien échoue. Le corps d'un lookbehind est compilé
  pour lire de droite à gauche ;
- `matcher.rs` exécute ces instructions sur les unités UTF-16, une paire de
  substitution comptant pour un caractère avec `u`. Les choix à reprendre et
  l'annulation de chaque écriture (groupes, compteurs) vont sur une seule
  pile allouée sur le tas : aucune récursion, et revenir en arrière restaure
  exactement l'état du choix. Un lookaround pose une marque sur cette pile ;
  quand son corps réussit, les choix au-dessus disparaissent (il est
  atomique) et les annulations restent. Un caractère quantifié (`\s+`,
  `[a-z]*`, `.*`) est consommé d'un coup, sans un cadre par caractère ;
- l'insensibilité à la casse compare des formes canoniques, par classes
  d'équivalence générées depuis Node.js (`tests/data/gen-regexp-case.js`
  écrit `case_data.rs`) : sans `u`, le `Canonicalize` de la norme fondé sur
  `toUpperCase` avec ses exceptions, vérifié contre V8 pour les 65 536 unités
  de code, en littéral et en classe ; avec `u`, le pliage simple, trouvé en
  cherchant chaque point de code ayant une casse parmi tous les autres et
  vérifié pour chaque paire de chaque classe par une référence arrière. Une
  classe est fermée sur ces équivalences une fois, à la compilation. `\w` et
  `\b` avec `u` et `i` comptent `ſ` et le signe kelvin, comme la norme ;
- le coût est compté : chaque instruction et chaque retour arrière comptent
  dans la limite de pas (huit instructions pour un pas), si bien qu'un motif
  exponentiel (`(a+)+b`) finit sur une `Limit` au lieu de bloquer. Compiler
  un motif compte un pas par unité, et prend un temps en proportion : la
  fermeture d'une classe ne visite que ses caractères ayant une casse, les
  groupes de même nom se vérifient par intervalles d'indices, les
  références à un nom partagent une liste. La pile de retour arrière est
  bornée à 4 M cadres et l'imbrication des groupes à 1 000 niveaux, au-delà
  desquels c'est aussi une `Limit` (V8 lève alors une `RangeError` ou
  `Stack overflow`, à d'autres seuils).

Côté JavaScript (`src/builtins/regexp.rs`) :

- `RegExp`, avec ou sans `new`, depuis une chaîne et des drapeaux ou depuis
  une autre expression (`RegExp(re) === re`), drapeaux `d g i m s u y` ;
  `RegExp.escape` ;
- `exec` (tableau avec `index`, `input`, `groups` sans prototype, `indices`
  avec `d`), `test`, `toString`, les accesseurs `source` (avec `/` et les fins
  de ligne échappés comme V8), `flags`, `global`, `ignoreCase`, `multiline`,
  `dotAll`, `unicode`, `unicodeSets`, `sticky`, `hasIndices`, y compris sur
  `RegExp.prototype` lui-même et leurs `TypeError` sur un autre objet ;
- `lastIndex`, propriété propre modifiable, ni énumérable ni supprimable, avec
  la sémantique de `g` et `y` ; avec `u`, un `lastIndex` au milieu d'une
  paire repart du début de la paire, comme V8 ;
- `match`, `replace` et `replaceAll` (`$$ $& $\` $' $n $nn $<nom>`, fonction
  appelée avec les groupes et l'objet `groups`), `search`, `split` avec
  limite et groupes ;
- `console.log` montre `/a/g`, ses propriétés propres
  (`/a/g { x: 1 }`), `[RegExp: null prototype]` ou le nom du constructeur
  comme Node.js, y compris imbriqué ; `String(re)` donne `/a/g`,
  `Object.prototype.toString` `[object RegExp]`, `typeof` `"object"`.

Conception :

- un objet `RegExp` est un objet interne (`Internal::RegExp`) dont les
  éléments portent la source et les drapeaux, en chaînes ; sa forme compilée,
  qui ne contient aucune valeur du script, vient d'un petit cache par fil
  d'exécution (donc par exécution), indexé par source et drapeaux ;
- le moteur n'a pas de symboles : le protocole de la norme
  (`Symbol.match`, `Symbol.replace`…) est suivi directement. Une méthode de
  chaîne qui reçoit un objet héritant de `RegExp.prototype` appelle la
  méthode de `RegExp.prototype`, qui lit `flags`, `exec`, `lastIndex` et
  `constructor` par des lectures de propriétés ordinaires, comme la norme :
  un `exec` ou un `flags` propre du script est appelé exactement quand V8
  l'appelle. Une expression qui ne redéfinit rien de tout cela prend un
  chemin plus court aux résultats identiques ;
- l'API est prête pour les littéraux `/a/g` : `Regex::new(motif, drapeaux)`
  compile une fois, `Regex::exec` cherche ensuite ;
- les accesseurs de `RegExp.prototype` sont un nouveau genre de membre
  intégré (`Member::Getter`), lu comme un accesseur par la recherche de
  propriétés ; écrire `re.source` est ignoré hors mode strict et lève la
  `TypeError` de V8 en mode strict.

Refusé plutôt qu'approché :

- les échappements de propriétés Unicode `\p{…}` (il faudrait les tables de
  toutes les propriétés), le drapeau `v`, les statiques historiques
  `RegExp.$1`…, `compile` ; `matchAll`, refusé d'abord faute d'itérateurs,
  est venu avec M6p ;
- un résultat qui contiendrait une moitié de paire de substitution (`.` sans
  `u` sur `😀`), que les chaînes du moteur ne peuvent pas porter ; tester ou
  chercher reste possible ;
- les noms de groupes hors ASCII, comme les identifiants du moteur ;
- deux comportements de V8 qui s'écartent de la norme : des groupes de même
  nom qui peuvent participer ensemble au même résultat, que V8 accepte dans
  quelques cas ; et, avec `i` venu seulement d'un modificateur, un caractère
  hors Latin-1 ayant des équivalents Latin-1 (`(?i:ſ)`), ou sans `u` une
  classe qui n'atteint un caractère Latin-1 que par un tel caractère
  (`(?i:[Ÿ])` et `ÿ`) : V8 ne les fait pas correspondre quand la chaîne est
  stockée sur un octet par caractère, une représentation interne qu'aucun
  script ne voit ;
- convertir en chaîne une expression dont `source` ou `flags` est un
  accesseur du script, poser `lastIndex` sur `RegExp.prototype` (les
  prototypes intégrés ne se modifient pas), `%o` d'une expression ayant des
  propriétés propres.

Limite connue : V8 compile les motifs paresseusement et lève
`Regular expression too large` au premier `exec` d'un motif d'environ un
million de caractères ; le moteur l'accepte.

Vérification :

- 753 cas calculés par Node.js (`tests/data/gen-regexp.js`), chacun dans un
  contexte neuf : chaque message d'erreur de syntaxe de V8, l'annexe B, les
  quantificateurs et la remise à zéro des groupes, les lookarounds et
  références arrière dans les deux sens, la casse dans les deux modes, les
  paires de substitution, `lastIndex`, les méthodes de chaînes, les `exec`
  redéfinis par le script, l'affichage ;
- 400 programmes aléatoires dans les tests (`gen-regexp-programs.js`) :
  motifs tirés sur un petit alphabet choisi pour la casse (`s S ſ k K K ß ẞ`,
  un caractère astral, des fins de ligne), drapeaux et chaînes au hasard,
  passés à `exec`, `replace`, `split`, `match` et `search`, résultats
  `indices` et `$<nom>` compris ; et 60 000 de plus hors du dépôt avec
  `nav-js batch`, sur trois graines : 60 000 identiques, erreurs de syntaxe
  comprises. Les séries précédentes avaient trouvé quatre sortes d'écarts :
  un groupe non capturant autour d'un lookaround se quantifie chez V8, les
  drapeaux que V8 ne restaure pas (tous deux corrigés), et les deux
  comportements de V8 refusés plus haut, que le générateur écarte. 10 000
  programmes ciblés de plus mêlent modificateurs, `\w`, `\W`, `\b` et
  classes : tous identiques ;
- les classes de casse vérifiées aussi sur des chaînes stockées sur un
  octet, où V8 se comporte autrement : c'est ce qui a montré le cas des
  classes sous `(?i:…)` refusé plus haut ;
- mémoire : expressions, résultats et objets `groups` pris dans des cycles,
  gardés par des fonctions de remplacement, puis une erreur de syntaxe, la
  limite de pas au milieu d'un retour arrière ou un refus : aucun objet
  vivant à la fin ;
- limites, en debug : neuf motifs exponentiels finissent sur la limite de
  pas, 5 000 groupes imbriqués sur la limite d'imbrication, 900 niveaux
  passent, `^a*$` sur un million de caractères n'empile rien ; la
  compilation de 100 000 classes sous `i` atteint la limite de pas, et
  5 000 groupes d'un même nom, avec 5 000 références, compilent vite.

Mesures release, médiane de 7 exécutions, binaires d'avant et d'après
alternés trois fois : les onze charges existantes ne bougent pas au-delà du
bruit (`library` 23,3 à 23,8 ms avant, 23,3 à 23,6 ms après ; `objects` 32,4
à 34,2 ms contre 33,7 à 34,4 ms ; `fib` natif 440 à 442 µs contre 444 à
458 µs). Une charge d'expressions régulières (une boucle `exec` à groupes
nommés, un `split`, deux `replace` dont un par fonction, sur 27 000
caractères) prend 17,6 ms, contre 3,4 ms à V8 au premier lancement et
2,3 ms à chaud : V8 compile ses motifs en code machine. Une boucle `exec` sur
une même chaîne ne la reconvertit pas en UTF-16 à chaque appel ; sans cela,
elle était quadratique.

### M6p — objets itérateurs

Écrits par un agent en parallèle de `js-compiler`.

Ajouté :

- `keys()`, `values()` et `entries()` de `Map`, de `Set` et des tableaux,
  et `String.prototype.matchAll`, qui rendent des objets itérateurs comme
  ceux de V8. `next()` rend un nouvel objet `{ value, done }` ; un itérateur
  fini le reste, même si sa collection grandit ensuite. Un itérateur de map
  ou de set est vivant comme `forEach` : les entrées ajoutées pendant le
  parcours sont vues, les supprimées sautées, `clear` le ramène au début
  des entrées à venir, et le compactage ne se voit pas. Un itérateur de
  tableau relit la longueur à chaque pas et donne `undefined` pour un
  trou ;
- les prototypes de V8 : `%MapIteratorPrototype%`, `%SetIteratorPrototype%`,
  `%ArrayIteratorPrototype%`, `%StringIteratorPrototype%` (que seul
  `for…of` utilise : sans `Symbol.iterator`, aucun script ne peut obtenir
  un itérateur de chaîne) et `%RegExpStringIteratorPrototype%` héritent de
  `%IteratorPrototype%`, qui hérite d'`Object.prototype`. Chacun a son
  `next` (longueur 0, nom `next`), seul nom propre (`Object.getOwnPropertyNames`
  rend `['next']`) ; `Object.prototype.toString` donne `[object Map
  Iterator]`, et `[object Iterator]` pour le prototype commun. Un `next`
  appelé sur un autre receveur lève l'erreur de V8 (`Method Map
  Iterator.prototype.next called on incompatible receiver #<Object>`,
  `%RegExpStringIterator%.prototype.next` pour `matchAll`), le receveur
  décrit comme V8 le décrit sans exécuter de code (`[object Map Iterator]`,
  `[object Object]` pour `%IteratorPrototype%`, dont `constructor` et
  `Symbol.toStringTag` sont des accesseurs) ;
- les itérateurs sont itérables : `for…of`, l'étalement, la
  déstructuration, `Array.from`, `Object.fromEntries`, `new Map`,
  `new Set`, `Map.groupBy`, `Promise.all` et ses voisins et
  `AggregateError` les acceptent et partagent leur place avec le script :
  sortir d'une boucle `for (k of it)` laisse `it` à l'entrée suivante, les
  itérateurs intégrés n'ayant pas de `return`. Une seule classification des
  itérables (`builtins::iterator::classify`) sert maintenant à tous ces
  consommateurs, qui acceptent aussi les maps et les sets là où seuls les
  tableaux et les chaînes l'étaient (`Promise.all(set)`,
  `Object.fromEntries(map)`) ;
- `matchAll` suit la norme : une expression non globale lève
  `String.prototype.matchAll called with a non-global RegExp argument`,
  des `flags` absents `The .flags property of the argument to
  String.prototype.matchAll cannot be null or undefined` ; l'itérateur
  parcourt une copie de l'expression, faite avec ses `flags` relus comme le
  fait la norme (accesseur du script compris) et partant de son
  `lastIndex` (l'original n'est jamais modifié, un `exec` redéfini sur lui
  n'est pas copié), avance `lastIndex` après une correspondance vide (par
  point de code avec `u`) et rend les tableaux de `exec` (`index`, `input`,
  `groups`, `indices`). Une chaîne, `null` ou rien deviennent une
  expression avec `g` ;
- `console.log` comme Node.js 24 : `[Map Iterator] { 1, 2 }`,
  `[Map Entries] { [ 1, 'a' ], [ 2, 'b' ] }`, `[Set Iterator] { 1 }`,
  `[Set Entries] { [ 1, 1 ] }`, avec les seules entrées qui restent,
  prévisualisées sans avancer l'itérateur (`[Map Iterator] {  }`, deux
  espaces, une fois fini), cent au plus puis `... 20 more items`, une par
  ligne au-delà de 80 colonnes, les propriétés propres ensuite,
  `[Object [Map Iterator]]` au-delà de la profondeur ; `Object [Array
  Iterator] {}`, `Object [RegExp String Iterator] {}`, et
  `Object [Iterator] {}` pour le prototype commun.

Conception :

- un itérateur est un objet `Internal::Iterator(IterSource)` (tableau,
  chaîne, map, set ou `matchAll`) dont les éléments tiennent l'état : ce
  qu'il parcourt (`undefined` une fois fini, ce qui le lâche), sa place
  (indice, octet de la chaîne, poignée du curseur de la map), la valeur
  courante de `for…of`, ce qu'il donne (clés, valeurs ou entrées, les
  drapeaux de `matchAll`) et la chaîne de `matchAll`. Le comptage de
  références et la passe de cycles voient tout ;
- l'itérateur caché de `for…of` est un objet du même genre : un nouvel
  itérateur pour un tableau, une chaîne, une map ou un set, et pour un objet
  itérateur un itérateur caché qui le fait avancer, dont la valeur courante
  ne change donc qu'au pas de la boucle (`for (o[it.next().value] of it)`).
  Le `finally` caché ne ferme plus rien : il remet `undefined` dans la
  variable cachée, et l'objet qui meurt rend son curseur ;
- un itérateur de map ou de set rend son curseur quand il arrive au bout,
  et quand il meurt avant : dans le `Drop` de `JsObject` (`take_children`,
  donc aussi par la liste de travail) et dans la passe de cycles, avant de
  vider l'objet. La map est prise par `try_borrow_mut` : empruntée à ce
  moment, ce qu'aucun chemin connu ne fait, elle garde le curseur plutôt
  que de paniquer. La poignée est oubliée en même temps, si bien qu'un
  curseur n'est jamais rendu deux fois, même quand une autre itération a
  repris sa poignée. Une fonction `async` suspendue dans
  `for (const x of map)` puis abandonnée ne laisse donc plus de curseur
  inscrit dans la map : son cadre meurt avec sa promesse, et l'itérateur
  caché avec lui. `nav_js::open_cursors()` compte les curseurs ouverts et
  pas encore rendus dans tout le processus ; une map qui meurt ne rend pas
  les siens, si bien qu'un curseur oublié se voit même une fois la map
  libérée ;
- les scripts ne peuvent pas donner à un itérateur un `next` ou un `return`
  propres, changer son prototype, ni faire hériter un objet d'un itérateur
  ou de leurs prototypes, et les prototypes intégrés ne changent pas : le
  protocole de la norme trouve toujours le `next` intégré et aucun
  `return`. Le moteur fait donc avancer les itérateurs directement, sans
  objet `{ value, done }`, et les fermer ne fait rien ;
- déstructuration d'un tableau, selon ce qui peut se passer entre deux pas.
  Des noms déclarés, sans valeur par défaut ou avec une valeur littérale, ne
  font tourner aucun code, et ce que fait le dernier élément (ou le reste)
  vient après le dernier pas : le motif prend alors d'abord ce qu'il lui
  faut (un tableau tel quel, sinon autant de valeurs que d'éléments, trous
  compris, et tout pour un reste), puis lit par indice, comme avant
  (`const [k, {v}]`, `const [x = 0, y = 0]`). Un tableau littéral neuf, que
  rien d'autre n'atteint, est toujours lu ainsi. Une affectation à des noms
  ne fait tourner aucun code mais peut lever (constante, zone morte) : elle
  fait avancer un itérateur du script élément par élément (`IterAt`), qui
  ne doit pas avoir avancé au-delà de l'élément qui a levé. Tout autre
  motif (valeur par défaut calculée, motif imbriqué ou cible de propriété
  avant le dernier élément) avance élément par élément, même sur un
  tableau, dont l'itérateur reste fini une fois la longueur atteinte. Une
  fois le motif fini, la variable cachée lâche l'itérateur, qui rend son
  curseur sans attendre la fin de la fonction.

Refusé plutôt qu'approché :

- les méthodes d'aide d'ES2025 (`map`, `filter`, `take`, `drop`, `flatMap`,
  `reduce`, `toArray`, `forEach`, `some`, `every`, `find`), le `constructor`
  de `%IteratorPrototype%` (un accesseur qui rend `Iterator`, et dont le
  mutateur crée une propriété propre) et la globale `Iterator` ;
  `Object.getOwnPropertyNames` de `%IteratorPrototype%` donne leurs noms,
  dans l'ordre de V8, mais les lire ou demander `'map' in it` est refusé.
  `hasOwnProperty` refuse aussi, maintenant, les membres non fournis de
  `Math`, `JSON` et `console`, où il répondait `false` ;
- un `next` ou un `return` propre sur un itérateur, changer son prototype,
  un objet qui hérite d'un itérateur ou de leurs prototypes : le protocole
  appellerait le script ;
- `Array.prototype.keys`, `values` et `entries` sur autre chose qu'un
  tableau (`null` et `undefined` lèvent l'erreur de V8), et plus
  généralement itérer un objet qui hérite de l'itérateur d'un tableau, d'une
  chaîne ou d'une collection (`[...Object.create([1, 2])]`) : V8 le
  parcourrait comme un array-like ;
- itérer `%IteratorPrototype%` lui-même ; `%s`, `%o` et `%j` d'un
  itérateur, comme d'une map ;
- `matchAll` quand le `constructor` de l'expression a un `Symbol.species`
  autre que `RegExp` lui-même (une classe qui étend `RegExp`, `Map`…) : il
  construirait la copie ; une correspondance qui couperait une paire de
  substitution, comme ailleurs.

Défauts trouvés en route, présents avant, corrigés :

- `[...Object.create([1, 2])]`, `for (x of Object.create([1]))` et
  `const [a] = Object.create(['x'])` levaient « is not iterable » là où V8
  parcourt l'objet : refusés ; `[...Map.prototype]` levait « is not
  iterable » au lieu de `Method Map.prototype.entries called on
  incompatible receiver #<Map>` ;
- `const [a = arr.push(1, 2), b] = arr` sur un tableau vide donnait
  `b === 2`, où l'itérateur de V8 est fini dès le premier pas ; une valeur
  par défaut qui change une map pendant sa déstructuration n'était pas
  vue ; `Array.from(arr, f)` lisait tout le tableau avant d'appeler `f`,
  qui peut le changer ;
- `Object.fromEntries(null)` : V8 dit `undefined is not iterable` ;
- les messages qui décrivent une valeur sans exécuter de code :
  `class A extends []` disait `#<Array>` (V8 : `[object Array]`), une
  erreur `#<Error>` (V8 : son texte), une expression régulière `#<RegExp>`,
  un objet sans prototype `#<Object>` ; `RegExp.prototype.exec.call(o)`
  nommait le constructeur trouvé par `instanceof` plutôt que le
  `constructor` de `o`. `heap::shown` et la description des receveurs de
  `RegExp.prototype` passent maintenant par `receiver_text`, la version du
  moteur de `NoSideEffectsToString`.

Vérification :

- 298 cas calculés par Node.js (`tests/data/gen-iterators.js`), chacun dans
  un royaume neuf dont la file de microtâches est vidée (le banc de
  `gen-async.js`) : `next` de chaque genre ; la collection qui change sous
  l'itérateur (ajout, suppression devant et derrière, suppression puis
  remise, `clear`, compactage à 40, 50 et 60 entrées, plusieurs
  itérateurs, dont un abandonné dont la poignée est reprise) ; état partagé
  entre `for…of`, `next`, étalement et déstructuration, affectation qui lève
  à mi-chemin et code du dernier élément compris ; fin définitive ;
  38 receveurs incompatibles et 14 descriptions de valeurs dans les
  messages ; étiquettes, prototypes et noms propres ; consommateurs
  (`Array.from` dont la fonction fait avancer l'itérateur, `new Map`,
  `Object.fromEntries`, combinateurs de promesses) ; itérateurs de tableaux
  qui grandissent ou rétrécissent ; `matchAll` (global, collant,
  correspondances vides avec et sans `u`, groupes nommés, `d`, chaîne,
  `null`, `flags` et `constructor` du script, `exec` redéfini sur
  l'original) ; 23 `console.log` ;
- 300 programmes aléatoires dans les tests
  (`tests/data/gen-iterator-programs.js`) : itérateurs des trois collections
  avancés par `next`, parcourus par des boucles qui sortent tôt, étalés,
  déstructurés et copiés pendant que les collections gagnent et perdent des
  entrées et se compactent, et `matchAll` sur des chaînes au hasard ;
  12 000 de plus hors du dépôt avec `nav-js batch`, sur quatre graines :
  tous identiques à Node.js ;
- mémoire (`tests/leaks.rs`) : itérateurs de chaque genre en cycle avec ce
  qu'ils parcourent, abandonnés à mi-parcours seuls ou en cycle, pendant
  que la map se compacte, boucles quittées par `break`, `return` et une
  exception, fonctions `async` suspendues dans une boucle sur une map ou
  sur un itérateur puis abandonnées, exécutions qui échouent (exception,
  limite de pas, refus) : ni objet vivant ni curseur ouvert après chacune ;
  20 000 boucles `async` abandonnées tiennent dans 2 000 objets. Ne plus
  rendre le curseur à la mort de l'itérateur fait échouer ces tests dès le
  premier cas.

Mesures release, médiane de 7 exécutions, binaires d'avant et d'après
alternés trois fois : les treize charges ne bougent pas au-delà du bruit
(`fib` natif 429 à 445 µs avant, 426 à 442 µs après ; `fib` de référence
48,4 à 49,3 ms contre 49,2 à 50,6 ms ; `collections` 61,1 à 61,6 ms contre
58,9 à 59,9 ms). Un premier binaire rendait l'interprète de référence 5 à
11 % plus lent sur des boucles arithmétiques qui ne touchent à rien de ce
qui a changé, et l'interprète typé 5 % sur `fib` : les tailles des nœuds
(`Expr` 88 octets, `Class` 2, `JsValue` 24) n'avaient pas bougé, un module
témoin de même taille ajouté à l'ancien binaire ne décalait
`numeric-loop` que de 2 %, et compilés en une seule unité de code les deux
binaires faisaient `numeric-loop` dans le même temps. Le code ajouté avait
redistribué les modules entre les unités de compilation, et les
conversions de `value.rs` et `convert.rs` que les interprètes appellent à
chaque comparaison (`compare`, `to_primitive`, `to_number`, `to_boolean`,
`strict_equals`) ne s'y mettaient plus en ligne. Elles sont maintenant
`#[inline]`, ce qui ne dépend plus du découpage.

Cinq charges écrites pour l'occasion, qui ne passent que par ce que les
deux binaires savent faire, restent dans le bruit : `for…of` sur un
tableau de 20 000 éléments, une map de 5 000 entrées déstructurées et un
set, étalements et reste (référence 109,5 à 111,7 ms contre 112,3 à
114,1 ms, typé 123 à 127 ms des deux côtés) ; 100 000 échanges
`[x, y] = [y, x]` (71 à 74 ms) ; `for (const [k, {v}] of pairs)` et
`const [a = 0, b] = pair` sur 20 000 paires (165 à 187 ms) ;
`const [a = 0, b]` seul (80 à 86 ms) ; `const [{v}, b] = [o, i]` (148 à
172 ms). Avant que la déstructuration ne prenne d'un coup ce qu'elle peut
prendre (dernier élément, valeurs par défaut littérales, tableau neuf),
avancer élément par élément coûtait 60 à 75 % sur ces trois dernières et
faisait passer les échanges de 72 à 114 ms.

### M6q — royaume de plusieurs scripts (étape 6a)

Une page exécute ses `<script>` l'un après l'autre sur un même tas, chacun
suivi de ses microtâches, et les déclarations du niveau supérieur de chacun
sont visibles des autres. `nav_js::Realm` fait cela : `run_script` compile
et exécute le script suivant, renvoie la valeur de sa dernière
instruction-expression du niveau supérieur (comme `Program::run`, et non la
valeur de complétion de JavaScript, qui diffère après un `if` ou un `try`)
et les lignes affichées ; `close` libère tout ce que les scripts ont fait.

- Fil d'exécution : le tas appartient à un fil ; un royaume a le sien, à
  grande pile, à qui il envoie chaque script. Deux royaumes, ou un royaume
  et `Program::run`, ne se partagent donc rien.
- Monde ouvert : un script de royaume est compilé en sachant qu'un autre
  script peut lire et changer ses globales et appeler ses fonctions. Ses
  déclarations du niveau supérieur sont toutes dans des cellules, donc de
  type quelconque ; ses fonctions les atteignent par captures et sont
  créées comme valeurs, avec leur spécialisation générique ; un nom qu'il
  ne déclare pas est cherché par son nom dans le royaume quand il s'exécute
  (`RealmGet`, `RealmSet`, `RealmTypeof`, `RealmUpdate`), ce qui couvre une
  fonction d'un premier script qui lit une globale qu'un script suivant
  déclare, `typeof x` comme test de présence et un `ReferenceError`
  attrapé. `Program::run` reste en monde clos : les bancs n'ont pas bougé.
- Instanciation (`GlobalDeclarationInstantiation`) : avant d'exécuter un
  script, ses déclarations sont confrontées à celles du royaume (`let`,
  `const` et `class` contre tout, `var` et `function` contre les lexicales),
  avec la `SyntaxError` de V8 ; en cas de conflit, rien n'est déclaré. Un
  `var` ou une fonction déclarés de nouveau gardent leur cellule, et une
  fonction remplace la valeur. Un `let` dont le script a échoué avant sa
  déclaration reste en zone morte : le lire d'un autre script donne
  `x is not defined`, l'écrire `Cannot access 'x' before initialization`,
  comme dans V8.
- Tables communes : les spécialisations de chaque script sont décalées à la
  suite de celles des précédents (`ir::relocate`), de sorte qu'une fonction
  d'un script appelée plus tard depuis un autre trouve son code sans que
  les objets fonction changent ; l'interprète de référence numérote ses
  fonctions par script.
- Échecs : un script qui lève une exception, atteint la limite de pas
  (comptée par script) ou est refusé laisse le royaume utilisable ; les
  microtâches restantes et les rejets non traités sont oubliés après son
  résultat, qui rapporte le premier rejet.

Refusé : l'objet global (`globalThis`, `window`, `this` au niveau
supérieur, un `var` vu comme sa propriété), donc l'affectation hors du mode
strict d'un nom que personne n'a déclaré, qui créerait une propriété ;
déclarer au niveau supérieur un nom que le moteur fournit (`Map`, `JSON`…).

Vérification : 86 suites de scripts calculées par Node.js, chacune exécutée
dans un même contexte `vm` (`tests/data/gen-realm.js`), dont les règles de
redéclaration, les zones mortes d'un script à l'autre, les fonctions qui
voient des globales déclarées après elles et les microtâches entre les
scripts, identiques à Node.js dans les deux interprètes ; tests de fuite
(cycles entre les globales de plusieurs scripts, fonction `async` en attente
pour toujours, scripts en échec) : plus aucun objet vivant à la fermeture,
et 5 000 objets faits et jetés sur la vie d'un royaume limité à 2 000.

### M6r — minuteries et tâches (étape 6b)

`setTimeout`, `setInterval`, `clearTimeout` et `clearInterval`, comme le
standard HTML les définit, sur l'horloge virtuelle d'un royaume :
`Realm::advance(ms)` avance l'horloge et exécute chaque minuterie échue
comme une tâche suivie de ses microtâches, dans l'ordre de l'échéance puis
de la création ; une exception dans une tâche est rapportée et les tâches
suivantes s'exécutent. Le délai et l'identifiant sont convertis en `long`
de WebIDL (`10.9` vaut 10, `2^32 + 5` vaut 5, un objet passe par son
`valueOf`) ; un délai négatif ou `NaN` vaut 0 ; au-delà de cinq niveaux
d'imbrication, un délai inférieur à 4 ms vaut 4 ms ; un intervalle est
reprogrammé après son rappel, sauf s'il s'est annulé ; les identifiants
commencent à 1 et `clearTimeout` annule aussi un intervalle.

Ces fonctions n'existent que dans un royaume : hors royaume, Node.js est la
référence, et ses minuteries sont des objets qui attendent au moins 1 ms.
La référence est ici un navigateur, Chromium : `tests/data/gen-timers.js`,
exécuté dans une page, lance chaque cas dans une `iframe` dont les
`<script>` s'exécutent l'un après l'autre, et rend la table. Le moteur
avance son horloge de la même attente que la page ; seuls l'ordre des
journaux et les erreurs sont comparés, pas les instants.

Refusé : un gestionnaire qui n'est pas une fonction (une chaîne serait
compilée comme du code).

Vérification : 36 cas exécutés par Chromium 156, identiques dans les deux
interprètes, dont l'ordre de 60 minuteries à délais mêlés, les conversions
du délai, les exceptions dans les rappels et le seuil d'imbrication (six
exécutions à 0 ms avant les 4 ms, mesuré cinq fois dans Chromium) ; test de
fuite : minuteries en attente qui tiennent des cycles, libérées avec le
royaume.

### M6s — objets de l'hôte (étape 6c)

Ce que l'embarqueur d'un royaume donne aux scripts, comme le DOM le fera :
l'API publique `Host` (`classes`, `globals`, `invoke`), que
`Realm::with_host` installe sur le fil du royaume avant tout script, et
`Realm::run_host`, qui y exécute une tâche de l'hôte, une distribution
d'événement par exemple, suivie de ses microtâches.

- Classes : chacune a un parent, des méthodes et des accesseurs ; le
  royaume fait pour chacune un prototype dont les membres sont des
  fonctions (`Callable::Host`) qui appellent l'hôte, énumérables comme Web
  IDL les définit, avec leur `name`, leur `length` et le texte
  `function f() { [native code] }`.
- Objets : un objet de l'hôte est connu par sa classe et une identité que
  l'hôte choisit ; le royaume lui donne une enveloppe (`Internal::Host`),
  toujours la même, gardée toute la vie du royaume, qui peut porter des
  propriétés du script.
- Receveur : un membre appelé sur autre chose qu'un objet de sa classe ou
  d'une sous-classe lève `TypeError: Illegal invocation`, comme dans les
  navigateurs ; `new` sur un membre lève l'erreur de V8.
- Valeurs : primitives et enveloppes passent telles quelles ; toute autre
  valeur arrive à l'hôte comme une poignée valable pendant l'appel, qu'il
  garde avec `keep` et rappelle plus tard avec `call` (un écouteur) ; une
  erreur que l'hôte rend est levée dans le script, avec sa sorte
  (`script_error("RangeError", …)`).
- Réentrance : l'hôte est partagé (`Rc`), et un membre peut appeler des
  scripts qui rappellent l'hôte : il ne doit pas garder d'emprunt de son
  état pendant un appel.
- Globales : `document` et les autres noms que l'hôte définit sont des
  liaisons du royaume, lisibles ; les déclarer ou les affecter est refusé.
  Hors d'un royaume, ces noms restent refusés.

Vérification : un hôte de test (`tests/host.rs`, deux classes, des
compteurs, des écouteurs) dans les deux interprètes : membres, accesseurs,
identité des enveloppes, énumération, receveurs refusés, erreurs de l'hôte,
écouteurs appelés depuis un script et depuis l'embarqueur avec leurs
microtâches ; test de fuite : enveloppes en cycle et écouteurs gardés,
libérés avec le royaume.

### M6t — liaisons DOM (étape 6d)

Une nouvelle crate, `nav-dom-js`, dont le moteur ne dépend pas (invariant 7) :
`Page` analyse un document avec `nav-html` (drapeau de scripts actif) et
exécute ses scripts dans un royaume dont l'hôte est le document `nav-dom`.

- Interfaces : `EventTarget`, `Node` (arbre, `textContent`, `appendChild`,
  `insertBefore`, `removeChild`, `contains`), `Document` (`documentElement`,
  `head`, `body`, `title`, `getElementById`, `querySelector`,
  `createElement`, `createTextNode`, `createComment`), `Element` (`tagName`,
  `id`, `className`, attributs, `innerHTML` (en écriture, par l'algorithme
  d'analyse de fragment de HTML avec l'élément pour contexte, via
  `nav_html::parse_fragment` et `Document::import`), enfants et voisins
  éléments, `querySelector`, `matches`, `closest`), `HTMLElement`,
  `CharacterData` (`data`, `length`), `Text`, `Comment`, `DocumentType`. Les
  messages de Chromium pour un argument manquant ou d'une autre sorte.
- `nav-dom` gagne `set_attribute`, `remove_attribute`, `set_character_data`
  et la sérialisation HTML de `innerHTML` (identique à Chromium sur un arbre
  d'échappements) ; un `NodeId` reste valable pour toujours, les nœuds
  n'étant jamais libérés : la question « tombstones ou générations » ne se
  pose pas encore. `nav-css` expose `SelectorList`, qui refuse les
  pseudo-classes qu'il ne sait pas faire correspondre : pour une feuille de
  style elles ne correspondent jamais, ce qui ferait mentir une requête.
- Refus : ce qui lèverait une `DOMException` (cycle, nœud absent, nom
  invalide, sélecteur non pris en charge) ; et les membres que les
  navigateurs ont et qui ne sont pas écrits, listés par interface : sans
  cette liste, `el.outerHTML` aurait lu `undefined` et `el.onclick = f`
  aurait créé une propriété en silence. Un accesseur modifiable dans les
  navigateurs mais pas encore ici (`innerHTML`, `document.title`) refuse
  l'écriture au lieu de l'ignorer.
- Hors liste, un membre inconnu reste lu `undefined`, comme une propriété
  absente : la liste couvre les membres courants, pas toute la plateforme.

La référence est Chromium : `tests/data/gen-dom.js`, exécuté dans une page,
lance chaque cas dans une `iframe` (le corps, puis les scripts en fin de
corps), attend, retire les `<script>` et lit `body.innerHTML`.

Vérification : 43 cas identiques à Chromium 156 dans les deux interprètes
(journaux, erreurs, corps final), dont un rendu de liste mis à jour par une
minuterie ; 11 refus ; test de fuite : enveloppes en cycle, nœuds créés,
minuterie en attente, tout libéré avec la page.

### M6u — événements (étape 6e)

`addEventListener`, `removeEventListener` et `click()`, avec l'algorithme
de distribution du standard DOM (sans arbres fantômes) : le chemin de la
cible au document est fixé d'abord ; les écouteurs de capture s'exécutent
de haut en bas, puis ceux de la cible (capture d'abord), puis, si
l'événement remonte, les autres en remontant. Options `capture`, `once`,
`passive` (un booléen ou un objet lu par ses accesseurs) ; un même écouteur
n'est ajouté qu'une fois ; ceux ajoutés pendant une distribution attendent
la suivante, ceux retirés ne s'exécutent plus ; `stopPropagation`,
`stopImmediatePropagation`, `preventDefault` (sans effet dans un écouteur
passif), `defaultPrevented` ; après la distribution, `currentTarget` vaut
`null` et `eventPhase` 0 ; un `click()` pendant le clic du même élément est
ignoré, comme dans Chromium. Une exception d'un écouteur est rapportée (une
ligne `Uncaught` dans la sortie) et les écouteurs suivants s'exécutent.
`Page::click` clique comme un utilisateur : l'événement est de confiance.

Les événements sont des objets transitoires de l'hôte, nouveauté de l'API
(`HostClass::transient`, `HostContext::wrap`, `Host::release`) : leur
enveloppe n'est pas gardée, le tas prévient l'hôte quand elle est libérée,
et l'hôte oublie l'événement ; 5 000 clics tiennent dans une limite de
3 000 objets. L'API gagne aussi `HostContext::get` (lire une option par ses
accesseurs), `same` (l'identité de deux poignées) et `report`.

Refusé : `dispatchEvent` et les constructeurs (`new Event`), un écouteur
objet (`handleEvent`), l'option `signal`, les coordonnées et touches de
`MouseEvent`.

Vérification : 21 cas identiques à Chromium 156 dans les deux interprètes
(`tests/data/gen-events.js`), clic de l'embarqueur, test de mémoire.

### M6v — scripts dans le moteur, sur option (étape 6f)

Avec la fonctionnalité Cargo `scripts` de `nav-engine`, `nav-viewer` et
`nav-cli` (désactivée par défaut, invariant 7 amendé),
`PageLoader::with_scripts` fait exécuter aux pages leurs scripts
classiques : le document est analysé avec le drapeau de scripts actif, ses
`<script>` (en ligne, ou chargés par `src`) s'exécutent dans l'ordre du
document dans une page `nav-dom-js`, `DOMContentLoaded` est envoyé au
document, puis les minuteries dues aussitôt s'exécutent ; le document
qu'ils laissent remplace celui de l'analyse pour les styles, la mise en
page et l'affichage. La page garde son royaume : `Page::click` envoie un
clic de confiance à un élément, puis reprend le document et le restyle en
entier (l'invalidation fine, M5, viendra ensuite) ; le visualiseur envoie
ainsi les clics hors des liens et refait la mise en page. Ce que les
scripts affichent ou lèvent est rendu par `Page::script_output`, et écrit
sur la sortie d'erreur par le visualiseur et le CLI.

Limites : un navigateur exécute un script classique quand l'analyseur
l'atteint ; ici, tous s'exécutent après l'analyse, ce qui change le
résultat d'un script qui lit les éléments après lui ou écrit le document.
Les modules et les blocs de données sont sautés, les attributs `async` et
`defer` ignorés (l'ordre du document fait foi), les images et feuilles
ajoutées par les scripts ne sont pas chargées, et il n'y a pas encore de
`window`.

Vérification : tests de `nav-engine` avec la fonctionnalité (dans
`scripts/check.sh`) : un script change texte et classe avant le style, un
script externe, modules et `nomodule` sautés, `DOMContentLoaded` et
minuterie à 0 ms, une erreur qui n'arrête pas les scripts suivants, deux
clics qui changent la page et son style, et rien sans l'option ; une page
construite par ses scripts rendue par `nav-cli`.

### M6w — objet global (étape 6g)

Relevé sur la page d'accueil de YouTube avec la fonctionnalité `scripts` :
42 scripts sur 42 échouaient à la compilation, presque tous sur `window`,
`self` ou `globalThis`. Un royaume a maintenant un objet global : la fenêtre
de l'hôte (`Host::global`) ou, sans hôte, un objet ordinaire.

- Il porte les globales du moteur (`Map`, `JSON`, `setTimeout`…) et
  `globalThis`, non énumérables ; la fenêtre ajoute `window`, `self`,
  `frames`, `parent`, `top` et `document` par sa classe `Window`, et liste
  ce qu'elle ne fournit pas encore (`location`, `navigator`, `fetch`…).
- `var` et les fonctions déclarées au niveau supérieur sont des propriétés
  adossées à leur cellule (`Slot::Cell`) : `window.x` et `x` sont la même
  case, la propriété n'est pas configurable ; un `var` posé sur une
  propriété existante en prend la valeur.
- Un nom qu'aucun script ne déclare est cherché sur l'objet global et ses
  prototypes, getters compris ; l'affecter hors du mode strict crée la
  propriété ; `this` au niveau supérieur, et dans une fonction non stricte
  appelée sans `this`, est l'objet global.
- Un nom que les navigateurs ont et que le moteur ne fournit pas
  (`Symbol`, `MutationObserver`…) n'est plus refusé à la compilation mais à
  l'exécution, quand il est lu : un script qui ne l'atteint pas tourne, et
  une prothèse posée sur `window` sert. Remplacer une globale du moteur
  (`Map = …`) est refusé, car le moteur la lit statiquement.
- Les événements remontent du document à la fenêtre (sauf `load`), et le
  moteur envoie `load` à la fenêtre après `DOMContentLoaded`.

Vérification : 27 cas de plus dans l'oracle des royaumes (Node.js, objet
global d'un contexte `vm`), tous identiques ; tests de la fenêtre dans
`nav-dom-js`. Sur YouTube, 16 scripts échouent encore, chacun sur un
obstacle différent (`arguments`, `Object.defineProperties`, `Symbol`,
`Image`, `performance`, `fetch`, `clientWidth`…), qui fixent les étapes
suivantes.

### M6x — `arguments` (étape 4, reprise pour YouTube)

L'objet `arguments` d'une fonction qui n'est pas fléchée (une fonction
fléchée voit celui de la fonction qui l'entoure) : propriétés indexées,
`length` et, hors du mode strict, `callee`, faits à l'appel avec tous les
arguments reçus ; `[object Arguments]` ; itérable comme un tableau. Une
fonction qui le nomme n'est plus appelée directement, pour garder les
arguments en trop. `Array.prototype.slice`, `join`, `indexOf`,
`lastIndexOf`, `includes`, `at` et `toString` s'appliquent à un objet
`arguments` (l'idiome `Array.prototype.slice.call(arguments)`) ; déclarer
`arguments` est permis hors du mode strict.

Refusé : dans une fonction non stricte aux paramètres simples, `arguments`
est lié aux paramètres (changer l'un change l'autre) ; une telle fonction
qui affecte un paramètre ou écrit dans `arguments` est refusée. `callee`
en mode strict (un accesseur qui lève) n'est pas fourni, ni les méthodes de
tableau qui rappellent du code sur un `arguments`.

Vérification : 37 cas calculés par Node.js (`tests/data/gen-arguments.js`)
dans les trois exécutions, et les refus du lien aux paramètres.

### M6y — `Date`

Ajouté, comme V8 l'a :

- le constructeur sous toutes ses formes : sans argument, l'heure courante ;
  avec un seul, la valeur d'une date copiée, une chaîne lue comme par
  `Date.parse`, toute autre valeur convertie en primitive puis en nombre ;
  avec deux à sept, l'année, le mois… en heure locale, une année de 0 à 99
  comptée dans les années 1900, les arguments en trop ni lus ni convertis.
  Appelé sans `new`, `Date` rend la chaîne de l'heure courante et ignore ses
  arguments. `Date.now`, `Date.parse`, `Date.UTC` ;
- tous les `get*` et `set*`, locaux et UTC, `getTime`, `valueOf`, `setTime`,
  `getTimezoneOffset`, `getYear` et `setYear` ; `toString`, `toDateString`,
  `toTimeString`, `toUTCString` et `toGMTString` (la même fonction, nommée
  `toUTCString`), `toISOString` (`RangeError: Invalid time value` pour une
  date invalide), `toJSON`, qui sert à tout objet ayant un `toISOString` ;
  les dates invalides (`NaN`, `Invalid Date`) et le rognage à ±8,64e15 ms ;
- l'arithmétique de `MakeDay`, `MakeTime`, `MakeDate` et `TimeClip` de V8,
  dans le même ordre d'opérations flottantes
  (`Date.UTC(1970, 0, 1, 1e17, -6e18)` vaut 0 par compensation exacte), et
  les bornes que le `MakeDay` de V8 met à l'année et au mois avant de les
  tronquer : `Date.UTC(835303, -1e7 - 0.5)` est NaN quand
  `Date.UTC(835303, -1e7 + 0.5)` ne l'est pas, ce que le standard ne dit
  pas ;
- l'ordre de V8 dans les setters, relevé avec des `valueOf` qui changent la
  date : le premier argument converti, puis la date lue, puis les autres
  arguments convertis, tous, même pour une date invalide ; `setUTCHours`
  lit la date après tous ses arguments. Le standard lit la date d'abord ;
- les conversions : une date passe par ses méthodes, `toString` d'abord
  sans préférence, comme le veut `Date.prototype[Symbol.toPrimitive]`, et
  de même un objet qui hérite de `Date.prototype` (`+`, gabarits,
  comparaisons, `==`, `join`, clés de propriétés, `toJSON`). `Math.*`,
  `isNaN` et `isFinite` convertissent maintenant leurs arguments par le
  script, `valueOf` d'un objet compris, dans l'ordre du standard. Ailleurs,
  une conversion faite hors de l'interprète refuse une date plutôt que de
  la convertir sans la bonne préférence (`'abc'.indexOf(date)`,
  `parseInt(date)`, le tri par défaut d'un tableau de dates, une date
  lancée et non rattrapée) ;
- `Object.prototype.toString` donne `[object Date]` (et `[object Object]`
  pour `Date.prototype`, objet ordinaire depuis ES2015) ; les erreurs de
  receveur de V8, qui diffèrent selon que la méthode est écrite en C++
  (`Method Date.prototype.setHours called on incompatible receiver #<Object>`)
  ou générée (`this is not a Date object.`) ;
- `console.log` comme Node 24 : la chaîne ISO ou `Invalid Date`, les
  propriétés propres ensuite, `[Date]` au-delà de la profondeur pour une
  date qui en a, un constructeur `Object` montré comme un objet ordinaire,
  `<ref *1>` ; `%s`, `%d` (la valeur de temps), `%i` et `%f` (NaN), `%j` et
  `%o` d'une date sans propriétés propres. `JSON.stringify` passe par
  `toJSON`.

Fuseau horaire : l'heure locale dépend d'un réglage de l'exécution,
`TimeZone`, une énumération qui n'a qu'une valeur, UTC, défaut de
`Program::run`, de `evaluate` et des royaumes (`Realm::set_time_zone` pour
la suite). En UTC, les méthodes locales égalent les méthodes UTC et
`toString` finit par `GMT+0000 (Coordinated Universal Time)`, comme V8 lancé
avec `TZ=UTC`. Le moteur n'a pas de base de données des fuseaux : aucun
autre décalage n'est deviné, une étape ultérieure ajoutera des variantes.

Horloge : `Date.now()` et `new Date()` lisent l'horloge du système ; dans un
royaume, l'heure du système à son démarrage plus son horloge virtuelle,
pour que dates et minuteries s'accordent : avancer le royaume de 50 ms
avance `Date.now()` de 50 ms exactement, et une minuterie voit l'heure de
son échéance.

Lecture des chaînes (`Date.parse` et le constructeur) : le format ISO tel
que le lit `ParseES5DateTime` de V8, extensions comprises (décalage
`+hhmm`, millisecondes de longueur quelconque, dont V8 garde les trois
premiers chiffres significatifs — `.0001234567891` donne 123 —, `24:00`,
`t` et `z` minuscules, années de six chiffres signées, jours jusqu'à 31 quel
que soit le mois) ; une chaîne que ce lecteur rejette après le `T` vaut NaN
sans autre essai, comme dans V8. Puis les formes que produisent
`toString`, `toUTCString` et `toDateString`, avec ce qu'en fait l'analyseur
historique de V8 : années de 0 à 99 dans les années 2000 ou 1900, année
négative illisible (NaN), décalage `GMT±hhmm` sans contrôle des minutes,
nom du fuseau entre parenthèses ignoré. Une chaîne sans chiffre hors des
parenthèses vaut NaN, puisque tout lecteur de V8 a besoin d'un nombre pour
le jour.

Refusé plutôt qu'approché :

- toute autre chaîne : V8 la passe à un analyseur historique qui accepte
  beaucoup, et pas toujours ce qu'on attend (`2020-6-15`, `2020-06-15 10:20`,
  `2020/06/15`, `-000000-06-15` qui donne le 15 juin 2001) ; le refus vaut
  mieux qu'une imitation partielle, ainsi que les champs des formes
  ci-dessus que V8 traite de façon étrange (secondes à partir de 60, jour
  hors de 1 à 31, parenthèses imbriquées) ;
- les fuseaux autres que UTC, faute de base de données ;
- `toLocaleString`, `toLocaleDateString` et `toLocaleTimeString`, qui
  demandent une locale ;
- changer le prototype d'une date (le défaut de conversion et l'affichage
  en dépendent), une classe qui étend `Date` ;
- `%s`, `%j`… d'une date qui a des propriétés propres, que Node inspecte à
  une autre profondeur ou convertit par son propre `toString` ;
- `Date.prototype[Symbol.toPrimitive]`, comme les autres symboles bien
  connus des prototypes intégrés.

Où vit une date : un objet interne (`Internal::Date`) dont le premier
élément est la valeur de temps, un nombre ; aucun champ de plus dans
`JsObject`, rien à voir pour la passe de cycles hors des propriétés
propres. Le code est dans `src/builtins/date.rs` ; les fichiers partagés
gagnent les entrées de `Date` (`builtins/mod.rs`, `heap.rs`), la préférence
de chaîne (`convert.rs`), l'affichage (`console.rs`), l'horloge et le
réglage du fuseau (`realm.rs`, `lib.rs`).

Vérification :

- 925 cas calculés par Node.js 24 lancé avec `TZ=UTC`
  (`tests/data/gen-dates.js`), chacun dans un contexte neuf et par les
  trois exécutants : chaque forme du constructeur, `Date.UTC` aux bornes de
  `MakeDay`, chaque format et chaque getter de 32 valeurs de temps (époque,
  29 février, années 0 à 99, années négatives, à cinq et six chiffres,
  extrêmes), chaque setter sur une date valide et invalide avec des
  arguments qui notent leur conversion et changent la date, débordements,
  années bissextiles, 122 chaînes à lire et la relecture des quatre formats
  de ces 32 dates, conversions, JSON, `console.log`, erreurs de V8. Node
  nomme le fuseau dans la locale d'ICU, qui sous Windows est celle du
  système (`temps universel coordonné`) et ne se change pas par
  l'environnement : le générateur remplace ce nom par celui qu'ICU donne en
  `en-US`, et aucun cas ne dépend de sa longueur ;
- 300 programmes aléatoires dans les tests
  (`tests/data/gen-date-programs.js`), 5 000 de plus hors du dépôt avec
  `nav-js batch`, tous identiques à Node.js ; 20 000 chaînes obtenues en
  mutant des chaînes lisibles, lues par `Date.parse` : 7 951 identiques,
  12 049 refusées (l'analyseur historique), aucune différente ;
- les refus ci-dessus, l'horloge hors royaume (par relations) et dans un
  royaume des deux interprètes (50 ms exactement), la mémoire
  (`tests/leaks.rs` : dates en cycle, conversions et `console.log` en
  boucle, setters dont l'argument retient un cycle, exceptions, refus et
  limite de pas après des cycles : aucun objet vivant).

Mesures release, médiane de 7 exécutions, trois tours alternés avec le
binaire d'avant (`b3bb8ad`) : l'interprète typé et le code natif ne bougent
pas (`fib` 42,3–42,7 contre 41,4–42,1 ms, 450 µs des deux côtés ;
`numeric-loop` 65,5–66,9 contre 65,3–67,0 ms ; `collatz` 58,8–59,0 contre
58,1–58,3 ms). L'interprète de référence, lui, est plus lent de façon
reproductible sur les charges numériques, qui n'exécutent aucune date :
`fib` 51,5–51,7 contre 53,6–54,7 ms (environ 5 %), `numeric-loop`
84,1–86,1 contre 89,7–92,3 ms (environ 6 %), `collatz` 64,6–65,8 contre
68,0–70,2 ms ; les autres charges restent dans le bruit de ce tour. Les
accélérations plus fortes du tableau (`fib` 114× → 121×) viennent de cette
référence plus lente, pas d'un gain. La cause n'est pas isolée : ni le
chemin de conversion (gardé hors ligne, `through_script`), ni `math.rs` et
`number.rs`, ni la porte de `heap.rs`, ni `#[inline(never)]` sur
`date::call` et `date::construct`, ni le passage de `Builtin` à plus de
256 variantes (46 variantes factices seules : pas d'écart), ni les seules
variantes de `Internal` et de `Global`, ni une seule unité de génération de
code, ni l'alignement forcé de toutes les fonctions et de tous les blocs ne
font disparaître l'écart, qui n'apparaît qu'avec le module complet ;
c'est vraisemblablement la façon dont le compilateur construit la boucle
de l'interprète de référence, comme pour l'écart de même taille sur `fib`
noté après M6p.

Fusion avec les symboles (M6aa), faite après coup : un symbole passé à
`Math.*`, `isNaN`, `isFinite`, au constructeur, à `Date.UTC`, `Date.parse`
ou à un setter lève l'erreur de V8 (« Cannot convert a Symbol value to a
number » ou « to a string »), après la conversion des arguments qui le
précèdent ; un receveur symbole est nommé `Symbol(desc)` dans les erreurs
de receveur, comme pour `Map`, `Set` et les expressions régulières ;
`Date.prototype` n'a sous les symboles bien connus que `Symbol.toPrimitive`,
refusé, et les autres s'y lisent `undefined` ; un objet qui hérite de
`Symbol.prototype` lève à toute conversion l'erreur de
`Symbol.prototype[Symbol.toPrimitive]`, avant ses `valueOf` et `toString` ;
`Date` n'est plus parmi les globales refusées de l'objet global.
Vérification : 23 cas ajoutés à `tests/data/gen-dates.js` (948 en tout),
7 à `tests/data/gen-symbols.js`, et 7 refus dans `tests/dates.rs`.

### M6z — chemins courts (étape 7, vitesse)

Neuf commits d'un agent, fusionnés après les dates (M6y) et les symboles
(M6aa). Chaque chemin court rend exactement ce que rend le chemin long, ou
lui laisse la main ; aucun ne refuse rien de nouveau.

- **Lectures et écritures de propriétés de l'IR typé**
  (`heap::get_data`, `heap::set_data`). Une clé écrite (`o.nom`,
  `{nom: …}`) est convertie une fois à la compilation (`ir::StaticKey` :
  le nom, partagé par tout le script, et son indice de tableau s'il en est
  un) ; chaque site d'accès garde un indice (`PropertyHint`) : la place où
  il a trouvé la propriété la dernière fois, vérifiée à chaque usage.
  La lecture rend directement un élément présent d'un tableau, la longueur
  d'un tableau, une propriété de données propre de tout objet, ou une
  propriété de données trouvée en remontant une chaîne d'objets ordinaires
  (`Class::Object`) ; l'écriture remplace un élément présent d'un tableau
  sans propriété nommée, ou la valeur d'une propriété de données propre
  inscriptible d'un objet ordinaire, d'une erreur, d'un tableau ou d'une
  fonction. Tout le reste prend le chemin long (`builtins::get` et
  `builtins::set`) : clé symbole, accesseur (propre ou hérité), propriété
  en lecture seule, cellule d'une variable globale, propriété absente ou à
  ajouter, élément hors du tableau, objets intégrés (`Date`, `Map`,
  `arguments`, enveloppes de l'hôte, espaces de noms comme `Math`) au-delà
  de leur liste propre, prototype qui n'est pas un objet ordinaire,
  primitives, membres intégrés des fonctions (`length`, `name`,
  `prototype` pas encore créé).
- **Opérations dynamiques** : les opérandes restent sur la pile (plus de
  vecteur par opération) ; `+` et les comparaisons `<`, `<=`, `>`, `>=` de
  deux nombres se calculent sans passer par les conversions. Une date, un
  symbole, un objet, une chaîne, `null`, `undefined` ou un booléen prend
  toujours `convert::add` ou `convert::compare`.
- **Appels** : une fonction du script qui n'est pas une classe est appelée
  sans cloner ce que l'objet fonction rapporte d'elle ; les arguments
  deviennent les cases de l'appelé sans second vecteur ; les vecteurs des
  appels finis (vidés, ils ne gardent aucun objet en vie) servent aux
  appels suivants, y compris aux rappels de `forEach`, `map`, `filter`,
  `reduce`, `sort`, `Array.from` et `Map`/`Set.prototype.forEach`
  (`Args::call_with`).
- **`%` en code natif** : deux entiers de valeur absolue inférieure à 2^53,
  le diviseur positif, prennent le reste entier ; le reste d'un dividende
  négatif ou de `-0` qui tombe à zéro est `-0`. Tout autre cas (NaN,
  infinis, fractions, diviseur nul ou négatif, grands nombres) appelle
  `fmod` comme avant.
- **Écriture des nombres** : un entier de valeur absolue inférieure à 2^53
  s'écrit avec ses chiffres, sans le formatage des flottants (tout entier
  voisin étant un nombre, ce sont exactement ses chiffres les plus courts) ;
  `-0` s'écrit `0`.
- **Passe des cycles** : les adresses d'objets sont hachées par une
  multiplication au lieu du hachage à clé par défaut.
- **Banc** : cinq charges « page » ajoutées (`records`, `markup`,
  `emitter`, `array-methods`, `classes`).

Deux corrections à la fusion, la branche datant d'avant les symboles :

- `find_named` et la remontée de `get_data` comparaient la clé rangée
  (désormais `heap::Key`, nom ou symbole) à un nom : elles ne comparent
  plus qu'aux clés `Key::Name`. Les chemins courts prennent une clé
  empruntée, `heap::DataKey` (un indice ou un `&Arc<str>`), qui n'a pas de
  variante symbole : `PropertyKey::as_data` rend `None` pour un symbole, qui
  garde ainsi les vérifications du chemin long (symboles bien connus
  refusés sur les prototypes du DOM, membres intégrés sous un symbole).
- `StaticKey` gardait une `PropertyKey`, dont la variante symbole tient un
  `Rc` : le programme compilé n'était plus `Send` ni `Sync`, alors qu'il est
  construit et exécuté sur un fil à part. Elle garde maintenant le nom et
  son indice éventuel ; le chemin court l'emprunte sans rien cloner, et le
  chemin long fabrique sa `PropertyKey` (un `Arc` cloné, comme avant la
  branche) une fois par passage sur le site, seulement s'il est pris.

Le test des charges du banc demandait au plus 6 spécialisations ; les
nouvelles charges ont 8 fonctions. Il demande maintenant au plus une
spécialisation par fonction, plus une pour `dream-add` et deux pour
`typeof-dispatch`, qui appellent une fonction avec plusieurs sortes de
valeurs exprès.

Vérification : 118 cas calculés par Node.js (`tests/data/gen-fast-paths.js`,
avec `TZ=UTC`) dans les trois exécutions : symboles sur les chemins des
propriétés (y compris un symbole à la place qu'indique l'indice du site),
accesseurs et propriétés en lecture seule en mode strict et non strict,
`delete` puis écriture, propriétés qui changent de place, même nom lu sur
des objets de formes différentes, tableaux à propriétés nommées, trous et
lectures hors du tableau, `prototype` des fonctions, `arguments`, objets
intégrés, `+`, `<`, `<=` et `==` dynamiques, et `-`, sur toutes les sortes
de valeurs, `%` de 576 couples en code natif (fonction et boucle), entiers
écrits de trois façons et sommes de contrôle sur 6 000 et 2 000 entiers,
récursion, rappels imbriqués, exceptions au milieu d'un appel puis nouvel
appel, rappels qui lèvent dans `forEach`, `sort` et `reduce`. Un test
vérifie que les cas de `%` ont bien du code natif et que ceux de `+` et des
comparaisons sont bien des opérations dynamiques (`dyn.add`, `dyn.lt`,
`dyn.le`) ; une liste de refus
(`tests/fast_paths.rs`) garde les cas voisins que le moteur refuse
(`Object.defineProperty` qui redéfinit, `in` sur un tableau à trous,
`globalThis`, `Object.is`). Les fonctions `async` sont couvertes par les
tables existantes (`async.tsv`, `async-programs.tsv`), les générateurs
restent refusés.

Mesure (`nav-js bench --runs 7`, médianes, binaires de `39e737e` et de la
fusion alternés A, B, A, B ; deux tours chacun, valeurs du premier et du
second tour) : IR typé `fib` 44,5/44,0 → 32,3/32,3 ms, `dream-add`
45,1/45,1 → 29,1/29,1 ms, `typeof-dispatch` 60,3/60,7 → 47,7/47,9 ms,
`objects` 35,4/35,4 → 28,4/29,1 ms, `cycles` 31,1/30,7 → 27,1/27,0 ms,
`closures` 35,5/33,5 → 23,9/24,1 ms, `library` 27,0/27,1 → 15,4/15,1 ms,
`union-loop` 75,0/75,2 → 51,8/52,2 ms, `collections` 66,0/66,0 →
48,9/48,5 ms, `promises` 67,9/69,5 → 66,2/60,9 ms ; natif `numeric-loop`
2,9 → 2,5 ms, `collatz` 2,2 → 1,6 ms, `fib` inchangé (0,45 ms). Les
charges « page », absentes de l'ancien binaire : IR typé `records` 50,5/50,3,
`markup` 16,4/16,4, `emitter` 131,1/134,9, `array-methods` 37,2/36,9,
`classes` 100,7/101,3 ms. L'interprète de référence, qui ne partage avec ces
commits que l'écriture des nombres, le hachage de la passe des cycles et
les rappels des méthodes intégrées, gagne sur `string-build` (2,5 → 2,0 ms),
`dream-add`, `union-loop` et `collections`, mais est plus lent de façon
reproductible sur les charges numériques : `fib` 51,0/50,8 → 53,3/53,1 ms, `numeric-loop`
82,4/82,1 → 89,8/89,4 ms (environ 9 %), `collatz` 66,2/65,6 → 69,4/69,0 ms ;
cause non isolée, du même genre que les écarts notés après M6p et M6y.

### M6aa — symboles (étape 4, reprise pour YouTube)

Un nouveau type primitif, `symbol` : `Symbol()`, `Symbol.for`,
`Symbol.keyFor`, `description`, `Symbol.prototype.toString` et `valueOf`,
`[object Symbol]`, et les quinze symboles bien connus de V8
(`Symbol.iterator`, `toPrimitive`, `toStringTag`, `dispose`...).
Les conversions lèvent les erreurs de V8 (« Cannot convert a Symbol value
to a number » / « to a string ») ; seul `String(s)` donne `Symbol(desc)`.
Le code natif ne compile aucun symbole.

Clés symboles : une propriété est rangée sous un nom ou sous un symbole
(`heap::Key`) ; les symboles viennent après les noms dans l'ordre des clés,
comme dans la norme. `Object.keys`, `for…in`, `JSON` et
`getOwnPropertyNames` les sautent ; `Object.assign`, l'étalement `{...o}`,
le reste d'un motif et `Object.defineProperties` les copient ;
`Object.getOwnPropertySymbols` les liste ; `console.log` les montre comme
Node.js 24 (`{ a: 1, Symbol(k): 2 }`, description échappée).

Les objets intégrés ont sous les symboles bien connus ce qu'ils ont dans
V8, pour ce que le moteur fournit : `[Symbol.iterator]` des tableaux (la
même fonction que `values`), des chaînes, de `Map` (`entries`), de `Set`
(`values`), de `%IteratorPrototype%` (rend `this`) et d'`arguments` ;
`[Symbol.toStringTag]` de `Math`, `JSON`, `Map`, `Set`, `Promise`, `Symbol`
et des itérateurs. Une table dit quels symboles V8 met sur chaque objet
intégré : ailleurs, la lecture donne `undefined` comme dans V8.

Les clés calculées des méthodes et des accesseurs des littéraux nomment la
fonction à l'exécution (`[desc]` pour un symbole, `get k`), comme une
fonction anonyme rangée sous une clé calculée.

Refusé, faute de lecteur : définir une propriété sous un symbole bien connu
(le moteur l'ignorerait encore : `Symbol.iterator` d'un objet du script
attend le protocole d'itération), lire les propriétés intégrées non fournies
(`Array.prototype[Symbol.unscopables]`, `Symbol.prototype[Symbol.toPrimitive]`,
`Function.prototype[Symbol.hasInstance]`, `Symbol.species`, les méthodes
`Symbol.match`... des expressions régulières, tout symbole bien connu des
prototypes du DOM), lister les symboles d'un objet intégré qui en a, les
objets enveloppes `Object(s)`, les clés calculées des membres de classe et
une classe anonyme sous une clé calculée. Un symbole de l'utilisateur,
absent de tous les objets intégrés, s'y lit `undefined`.

Noms écrits avec des échappements Unicode (`\u0061`, `\u{61}`), avec les
erreurs de V8 ; un mot-clé ainsi écrit est refusé (son sens dépend de la
place).

Corrigé en chemin : les messages de V8 pour l'itération du résultat d'un
appel (« f is not a function or its return value is not iterable », sans le
`(...)` des appels), les cas que V8 écrit autrement étant refusés ; `%j` de
`console.log` (du JSON, plus l'inspection ; refusé pour un objet), `%d`
d'un symbole ; `\x0B` et les contrôles C1 échappés comme `util.inspect`.

Vérification : 223 cas calculés par Node.js (`tests/data/gen-symbols.js`)
dans les trois exécutions, et la liste des refus (`tests/symbols.rs`).

### M6ab — gestionnaires d'événements (étape 6, reprise pour YouTube)

Les attributs `onclick`, `onload`, `onerror`... de la fenêtre, de
`Document`, d'`Element` et d'`HTMLElement`, avec les listes exactes de
Chromium 156 (125 pour la fenêtre, 117 pour `Document`, 102 pour
`HTMLElement`, 8 pour `Element`). Un gestionnaire est un écouteur à part :
ajouté après ceux déjà là quand il est posé, il garde sa place quand on le
remplace, s'en va quand on y met autre chose qu'un objet, et
`addEventListener`/`removeEventListener` ne le voient pas ; la fonction est
lue au moment où il s'exécute, et `return false` annule l'événement.

Refusé : un objet qui n'est pas une fonction, les gestionnaires de `<body>`
que le navigateur renvoie à la fenêtre (`onload`, `onerror`...), les
gestionnaires écrits dans le document (`<button onclick="...">`), lus ou
atteints par un événement, et toute exception ou promesse rejetée non
traitée quand la fenêtre a des écouteurs `error` ou `unhandledrejection`
(le moteur ne fait pas encore d'`ErrorEvent`).

Vérification : 16 cas calculés par Chromium ajoutés à
`tests/data/events.tsv` (37 en tout, les deux interprètes), et les refus.

### M6ac — `performance.timing` (étape 6, reprise pour YouTube)

`performance.timing`, le `PerformanceTiming` hérité de Navigation Timing 1,
que trois scripts de YouTube lisent. Un seul objet par page, dont le
prototype hérite d'`Object.prototype` et porte les 21 attributs dans
l'ordre de Chromium 156 : accesseurs en lecture seule (`get navigationStart`,
longueur 0, sans `set`), énumérables et configurables ; `toJSON` vient
après eux. L'objet n'a pas de propriété propre et reste extensible ;
écrire un attribut est ignoré hors du mode strict.

Les valeurs sont des millisecondes entières depuis l'époque, sur l'horloge
du royaume (M6y) : son origine, l'heure système entière au démarrage du
royaume, est l'origine de `performance.now()`. Relevé dans Chromium 156,
sur une page servie en HTTP par `python -m http.server` :

- `navigationStart` est `performance.timeOrigin` arrondi par défaut (huit
  chargements, dont `…179,9` → `…179`), et `Date.now()` vaut
  `timeOrigin + performance.now()` arrondi par défaut. Chez nous l'origine
  est entière : `navigationStart` vaut l'origine, et chaque instant de la
  vie de la page vaut l'origine plus l'horloge virtuelle arrondie par
  défaut, ce que lit `Date.now()` au même moment.
- Pendant un script lu par l'analyseur, `domLoading` est posé ;
  `domInteractive`, `domContentLoadedEventStart`/`End`, `domComplete`,
  `loadEventStart`/`End` valent 0. Dans un écouteur de `DOMContentLoaded`,
  `domInteractive` et `domContentLoadedEventStart` sont posés,
  `domContentLoadedEventEnd` vaut encore 0, aussi dans ses microtâches.
  Dans un écouteur de `load`, `domContentLoadedEventEnd`, `domComplete` et
  `loadEventStart` sont posés, `loadEventEnd` vaut 0 ; une minuterie lancée
  de là le voit posé.
- Une connexion réutilisée (trois cadres chargés l'un après l'autre sur un
  serveur HTTP/1.1 qui garde la connexion) donne à `domainLookupStart`,
  `domainLookupEnd`, `connectStart` et `connectEnd` la valeur de
  `fetchStart` ; `requestStart` et `responseStart` venaient 2 et 3 ms
  après. `secureConnectionStart` vaut 0 en HTTP. `fetchStart` vient parfois
  une milliseconde après `navigationStart`.
- `unloadEventStart`/`End` valent 0 depuis un onglet neuf, et non nuls
  quand le document précédent était de la même origine.
- `responseEnd` valait 0 pendant les scripts de l'analyseur, sur une page
  de quelques octets.
- Dans un cadre `srcdoc`, où le générateur de la table charge ses cas,
  `fetchStart` vient avant `navigationStart` : la table ne compare donc pas
  l'ordre des phases, vérifié à part sous l'horloge virtuelle.
- Non observé, déduit : `loadEventEnd` vaut encore 0 dans les microtâches
  des écouteurs de `load`, comme pour `DOMContentLoaded`.

Chez nous le document est analysé avant que les scripts ne tournent, au
démarrage du royaume : l'analyse finit quand l'embarqueur envoie le premier
`DOMContentLoaded` au document, et le document est complet au premier
`load` envoyé à la fenêtre (qui finit aussi l'analyse si
`DOMContentLoaded` n'est pas venu). Les fins (`…EventEnd`) sont posées une
fois les écouteurs et leurs microtâches passés.

Choix là où la page n'a pas la notion :

- La page ne sait rien de la requête qui a apporté le document, faite
  avant le royaume. `fetchStart`, la résolution, la connexion,
  `requestStart`, `responseStart`, `responseEnd` et `domLoading` valent
  `navigationStart` : la connexion réutilisée, comme Chromium la note, et,
  par choix plutôt que par observation, une requête et une réponse venues
  dans la même milliseconde, ce qu'un chargement réel permet. Dans le
  moteur, l'horloge n'avance pas entre les scripts, `DOMContentLoaded` et
  `load` : tous les instants y valent `navigationStart` (`loadEventEnd`
  vaut 0 jusqu'à la fin de `load`). `responseEnd` n'est donc pas 0 pendant les scripts : le document
  est entier quand ils tournent.
- Pas de document précédent dont on aurait chronométré le déchargement :
  `unloadEventStart`/`End` valent 0.
- Refusé : `redirectStart` et `redirectEnd` (la page ne sait pas si la
  requête a suivi des redirections, et `nav-net` en suit),
  `secureConnectionStart` (elle ne sait pas si la connexion était
  chiffrée ; la valeur en HTTPS n'est pas vérifiée), `toJSON` (qui les lit ;
  Chromium donne d'ailleurs ses clés dans un ordre à lui, `connectStart`,
  `secureConnectionStart`, `unloadEventEnd`…), et le global
  `PerformanceTiming`, comme les autres interfaces que le moteur ne fournit
  pas. `timeOrigin`, `navigation` et les entrées restent refusés.

Écarts communs à toutes les classes de l'hôte, non corrigés ici (`toJSON`,
refusé, y est un accesseur et non une donnée) :
`Object.prototype.toString` donne `[object Object]` au lieu de
`[object PerformanceTiming]`, `constructor` est celui d'`Object`, le
prototype n'a pas de `constructor` propre, et le message d'une écriture en
mode strict nomme `#<Object>` au lieu de `#<PerformanceTiming>`.

Vérification : 11 cas calculés par Chromium 156 dans
`tests/data/timing.tsv` (forme, descripteurs, identité, écritures,
« Illegal invocation », attributs nuls pendant l'analyse), les valeurs à
chaque moment de la vie de la page sous l'horloge virtuelle, et 14 refus,
dans les deux interprètes.

### M6ad — `createElementNS` et `createEvent` (étape 6, reprise pour YouTube)

Deux scripts de YouTube s'arrêtaient sur `document.createElementNS` et
`document.createEvent`. Relevé dans Chromium 156 (`156.0.8078.129`), sur
une page vide servie en HTTP par `python -m http.server`.

**`createElementNS(namespace, qualifiedName[, options])`.** L'espace de noms
est un `DOMString?` : `undefined`, `null` et `""` donnent `null`, le reste
passe par `ToString` (`5` → `"5"`, un objet par son `toString`), sans autre
normalisation (`HTTP://WWW.W3.ORG/1999/XHTML` n'est pas HTML, une espace
finale non plus). Avec moins de deux arguments : `TypeError: Failed to
execute 'createElementNS' on 'Document': 2 arguments required, but only N
present.` Ce que donne Chromium :

- espace HTML : `localName` tel quel, `tagName`/`nodeName` en majuscules
  ASCII, l'interface HTML du nom (`HTMLDivElement`, `HTMLUnknownElement`
  pour `svg` comme `createElement('svg')`, `HTMLElement` pour `my-el`) ;
  `DIV` y donne `localName` `DIV`, `HTMLUnknownElement`, `<DIV></DIV>`, et
  ni `querySelector('div')` ni `querySelector('DIV')` ne le trouvent ;
- espace SVG : la casse est gardée partout (`foreignObject`,
  `linearGradient`), l'interface du nom (`SVGSVGElement`, `SVGGElement`…,
  70 interfaces pour 64 noms relevés), `SVGElement` pour un nom inconnu
  (`foo`, `discard`, `font`, `hatch`…) ; `className` y est un
  `SVGAnimatedString` ;
- espace MathML : `MathMLElement` pour tous les noms, casse gardée ;
- `null` ou un autre espace : `Element`, casse gardée, sans gestionnaires
  `onclick`… (`undefined`) ni `click` ;
- un préfixe : `svg:rect` donne `prefix` `svg`, `localName` `rect`,
  `tagName` `svg:rect`, `SVGRectElement`, et `outerHTML` écrit
  `<svg:rect></svg:rect>` (le nom qualifié, même en SVG) ; `a:b:c` est
  accepté (`prefix` `a`, `localName` `b`).
- Les erreurs sont des `DOMException` (`instanceof DOMException` vrai) :
  `InvalidCharacterError` (code 5) pour `""` (« The qualified name provided
  is empty. »), `1a`, `a b`, `-a`, `a>` (« … contains the invalid character
  '1'. »), `:a` (« … has an empty namespace prefix. »), `a:` (« … has an
  empty local name. ») ; `NamespaceError` (code 14) pour un préfixe sans
  espace (`null`, `p:a`), `xml:` hors de l'espace XML, `xmlns` ou `xmlns:`
  hors de l'espace XMLNS, et l'espace XMLNS avec un autre nom (« The
  namespace URI provided ('urn:x') is not valid for the qualified name
  provided ('xml:a'). »). Les règles assouplies de Chromium acceptent
  `a<b`, `é`, `a·`.
- Le troisième argument (`{}`, `null`, `5`, `{is: 'x-y'}`, `'x-y'`) ne
  change rien à ce qui est relevé.

Ce que Nav fournit : les noms sans préfixe faits d'une lettre ASCII puis de
lettres, chiffres, `-`, `.` et `_` (tous acceptés par Chromium), dans
n'importe quel espace sauf XMLNS ; l'élément est fait comme l'analyseur HTML
fait les siens (`Document::create_element_in_namespace`, l'espace `null`
noté par une chaîne vide), donc les styles et la mise en page le traitent
comme un élément SVG analysé : les sélecteurs de `nav-css` ne prennent que
les éléments HTML, et la mise en page ne regarde que `br` en HTML. Mais
`nav-layout` reconnaît `body` par son nom seul (l'arbre, le fond du
canevas), et `nav-engine` `base` (l'URL de base) et `img` (les images) :
ces trois noms, que l'analyseur ne fait jamais hors HTML, sont refusés hors
HTML. `a`, `area` et `title`, lus aussi par leur nom, ne servent qu'à la
cible d'un clic et au titre de la fenêtre, que les scripts ne voient pas. `Element` gagne `namespaceURI`, `prefix`
(toujours `null` : l'analyseur n'en donne pas, et les préfixes sont
refusés) et `localName`, pour les éléments analysés aussi. Deux classes
nouvelles : `SVGElement` et `MathMLElement`, sous `Element`, avec les 102
gestionnaires de Chromium (la même liste qu'`HTMLElement`) ; les autres
membres de `SVGElement` (`className`, `style`, `dataset`, `focus`…), ceux
de `MathMLElement`, et l'union des membres propres des 70 interfaces sous
`SVGElement` (253 noms : `viewBox`, `getBBox`, `createSVGRect`, `width`,
les constantes `SVG_*`…) sont refusés, sur tous les éléments SVG, comme
`HTMLElement` refuse `value` ou `href` sur tous les éléments HTML. Les
éléments SVG et MathML de l'analyseur prennent ces classes, au lieu
d'`Element` où `className` lisait une chaîne et `onclick` `undefined`.

Refusé : un préfixe (Nav n'a pas de préfixe dans `nav-dom`), les noms hors
de la forme ci-dessus (erreurs ou règles assouplies), `xmlns` et l'espace
XMLNS, `body`, `base` et `img` hors HTML, un nom HTML avec des majuscules (les sélecteurs et la feuille du
navigateur de Nav le prendraient pour sa forme en minuscules), tout
troisième argument autre qu'`undefined` (éléments personnalisés), et les
globaux `SVGElement`, `MathMLElement` et `DOMException`.

**Sélecteurs.** `querySelector`, `matches` et `closest` de Nav ne trouvent
jamais un élément hors HTML, ni comme sujet ni comme frère ou ancêtre,
alors que Chromium trouve `querySelector('svg')`. C'était déjà vrai pour le
SVG analysé ; c'est désormais refusé quand le résultat d'un candidat peut
dépendre d'un tel élément, dans l'arbre du nœud (celui du document ou un
arbre détaché). Pour un sélecteur fait seulement de types, d'`#id`, de
`.classe`, de `*` et des combinateurs descendant et enfant, qui ne regarde
que l'élément et ses ancêtres : l'élément hors HTML et ses descendants ;
pour les autres, aussi les frères qui le suivent avec leurs descendants
(`+`, `~`, `:first-child`… regardent en arrière) ; pour un sélecteur qui
contient `last`, `only` ou `empty`, tout le sous-arbre de son parent ; avec
`:has(` ou un échappement `\`, tout l'arbre. `querySelector` ne refuse que
s'il rencontre un candidat ainsi marqué avant de trouver :
`querySelector('p')` trouve un `p` placé avant un `<svg>`, et
`querySelector('#i')` un `i` placé après.

**`createEvent(interface)`.** Le nom est comparé sans casse ASCII.
`Event`, `Events`, `HTMLEvents` et `SVGEvents` donnent un `Event` ;
`MouseEvent(s)` un `MouseEvent` ; `CustomEvent`, `UIEvent(s)`,
`KeyboardEvent`, `FocusEvent`, `CompositionEvent`, `TextEvent`,
`MessageEvent`, `StorageEvent`, `HashChangeEvent`, `DeviceMotionEvent`,
`DeviceOrientationEvent`, `BeforeUnloadEvent`, `DragEvent`,
`TransitionEvent` leur interface ; `TouchEvent`, `KeyEvents`,
`PointerEvent`, `WheelEvent`, `ErrorEvent`, `PopStateEvent`,
`MutationEvent(s)`, `CloseEvent`, `ProgressEvent`, `AnimationEvent`,
`SVGZoomEvents`, `Foo`, `""`, `" Event"` lèvent `NotSupportedError` (code 9,
« Failed to execute 'createEvent' on 'Document': The provided event type
('Foo') is invalid. »). Sans argument : `TypeError … 1 argument required,
but only 0 present.` L'événement fait a `type` `""`, `bubbles`,
`cancelable`, `composed` (aussi pour `MouseEvents`), `isTrusted` et
`defaultPrevented` faux, `eventPhase` 0, `target` et `currentTarget`
`null`, et `timeStamp` l'instant de sa création (`11808.4` pour
`performance.now()` `11808.5` lu juste après : Chromium arrondit à 0,1 ms).

`initEvent(type, bubbles = false, cancelable = false)` : `type` par
`ToString` (`null` → `"null"`), les deux autres par `ToBoolean` ; sans
argument, `TypeError … 'initEvent' on 'Event': 1 argument required…`. Il
efface l'annulation et les arrêts de propagation, garde `target` (Chromium
ne le remet pas à `null`), et ne fait rien pendant que l'événement est
envoyé.

`dispatchEvent(event)` : `TypeError … 1 argument required…` sans argument,
`… parameter 1 is not of type 'Event'.` pour un autre objet ou `null`. Un
événement non initialisé lève `InvalidStateError` (code 11, « The event
provided is uninitialized. »), comme un événement en cours d'envoi. Sinon
l'envoi est celui des clics (M6ab) : capture, cible, remontée si `bubbles`,
la fenêtre au bout sauf pour `load` ; `isTrusted` devient faux (relevé avec
l'événement `load` d'un cadre, vrai avant, faux dans l'écouteur et après,
et de même après `initEvent`) ; une exception d'écouteur est signalée et l'envoi
continue ; le retour est `false` si l'événement a été annulé, et
l'annulation reste jusqu'au prochain `initEvent`, à travers les envois. Un
événement peut être renvoyé, plus tard aussi. Après l'envoi, `eventPhase`
vaut 0, `currentTarget` `null`, `target` reste, les arrêts sont effacés.

Ce que Nav fournit : `createEvent` pour `Event` et ses alias et pour
`MouseEvent(s)` (dont tous les membres propres restent refusés ; la liste
des refus gagne `fromElement`, `toElement`, `layerX`, `layerY`,
`initMouseEvent` et ceux d'`UIEvent` : `sourceCapabilities`, `initUIEvent`,
`pseudoTarget`), `initEvent`, et `dispatchEvent` sur les nœuds et la
fenêtre (qui ne le refuse plus). Refusé : les autres interfaces
(`CustomEvent`, `UIEvent`… : le moteur ne les a pas) et toutes les
`DOMException` (`NotSupportedError`, `InvalidStateError`) : le moteur ne
sait pas lever un objet qui soit à la fois `instanceof DOMException` et
`Error` avec son `code`, ce qui demanderait une interface et une levée
d'objets de l'hôte, hors de cette étape. `TouchEvent` est donc refusé, là
où une détection du tactile par `try`/`catch` attendrait l'exception.

`timeStamp` valait 0 pour tous les événements ; c'est désormais l'horloge
du royaume à leur création, ce que `performance.now()` lit au même moment,
pour les clics aussi.

**Identité des événements.** Les événements sont des objets éphémères de
l'hôte (`transient`) : un enveloppeur refait à chaque passage aurait perdu
`e === ev`, les propriétés posées par le script, et sa libération aurait
effacé l'état en plein envoi. `nav-js` passe donc à l'hôte l'enveloppeur
d'un objet éphémère comme une poignée (`HostValue::Script`) et non comme
`HostValue::Object`, et `HostContext::host_object` dit quel objet il
représente. `node_argument` n'accepte plus que des nœuds (avant, tout objet
de l'hôte sauf `EventTarget`, la fenêtre comprise), et un membre
d'`EventTarget` appelé sur `performance` est refusé : il arrivait au
chemin des nœuds avec l'identité 0, celle de la racine du document, si bien
que `performance.addEventListener` écoutait le document.

Écarts communs aux classes de l'hôte, non corrigés ici :
`Object.prototype.toString` donne `[object Object]` (Chromium :
`[object SVGGElement]`, `[object Event]`…), `constructor` est celui
d'`Object`. Vu, non touché : `HTMLElement` n'a pas
`focusGroup`/`focusGroupStart` dans sa liste de refus.

Vérification : 20 cas calculés par Chromium dans
`tests/data/create-element-ns.tsv` et 24 dans `tests/data/create-event.tsv`,
les membres de `tests/data/members.tsv` (511 noms, présents et refusés sauf
les gestionnaires), le `timeStamp` sous l'horloge virtuelle, `isTrusted`
d'un `load` du moteur réinitialisé ou renvoyé, 5 000 événements faits sans
s'accumuler, et 84 refus, dans les deux interprètes.

### M6ae — la taille de la fenêtre, et ce que demanderait `clientWidth` (étape 6, reprise pour YouTube)

Deux scripts de YouTube s'arrêtaient sur `innerWidth` de la fenêtre, puis
sur `clientWidth` d'`Element`. Relevé dans Chromium 156 (`156.0.8078.129`),
sur une page vide servie en HTTP par `python -m http.server`, chaque cas
dans un cadre `srcdoc` sans bordure dont le cas fixe la taille : c'est la
fenêtre de son document, si bien qu'aucune valeur ne dépend de la fenêtre du
navigateur.

**Ce que fait Chromium.**

- `innerWidth`, `innerHeight`, `outerWidth`, `outerHeight`,
  `devicePixelRatio`, `screenX`, `screenY`, `screenLeft`, `screenTop`,
  `scrollX`, `scrollY`, `pageXOffset`, `pageYOffset`, `screen` et
  `visualViewport` sont des propriétés **propres** de la fenêtre, absentes
  de `Window.prototype` (Web IDL place ainsi les membres d'une interface
  `[Global]`) : accesseurs `get innerWidth` (longueur 0) et `set innerWidth`
  (longueur 1), énumérables et configurables. `document` y est propre aussi,
  sans `set` et non configurable ; `addEventListener` reste sur
  `EventTarget.prototype`.
- Les nombres sont des entiers (`typeof` `number`) ; `screen` et
  `visualViewport` des objets. Dans un cadre de 300 × 200, `innerWidth` vaut
  300 et `innerHeight` 200, et le restent quand le document déborde : ils
  comptent la barre de défilement. Avec la barre classique de Windows
  (15 px), `document.documentElement.clientWidth` vaut alors 285 (relevé à
  part, hors de la table). Un cadre de 300,5 × 200,7 donne 301 × 201 : c'est
  l'arrondi de la taille du cadre, pas une règle pour une fenêtre
  fractionnaire.
- `[Replaceable]` : écrire l'un de ces membres, en mode strict ou non, le
  remplace par une propriété de données `{value, writable, enumerable,
  configurable}` toutes vraies, de la valeur écrite sans conversion (`'a'`,
  `{}`, `null`, `undefined`) ; les membres sont indépendants (`scrollY = 7`
  laisse `pageYOffset` à 0). `delete window.innerWidth`, avant ou après un
  remplacement, l'enlève : `'innerWidth' in window` devient faux, et lire
  `innerWidth` seul lève `ReferenceError`. L'accesseur appelé sur `{}` ou
  `document` lève `TypeError: Illegal invocation` ; sur `undefined` ou
  `null`, il agit sur la fenêtre (`set.call(null)` sans argument met
  `undefined`). `var innerWidth;` garde 300, `var innerHeight = 9` passe par
  le `set` et remplace.
- `resize` : un `Event` envoyé à la fenêtre seule (pas au document),
  `bubbles` et `cancelable` faux, `isTrusted` vrai, `eventPhase` 2, d'abord
  les écouteurs puis `onresize` dans l'ordre où ils ont été posés ; il vient
  à la mise à jour du rendu qui suit le changement de taille (un onglet
  caché la retarde : le générateur attend 1,5 s), pour la hauteur seule
  aussi ; les microtâches d'un écouteur passent avant l'écouteur suivant ;
  un `innerWidth` remplacé le reste.
- `devicePixelRatio`, `outerWidth`, `screenX`… sont des valeurs de la
  fenêtre du navigateur : la table ne les relève pas.

**Ce que Nav fournit.** `innerWidth`, `innerHeight`, `scrollX`, `scrollY`,
`pageXOffset`, `pageYOffset` et `devicePixelRatio`, propres à la fenêtre,
avec le remplacement de `[Replaceable]`. `nav-js` gagne pour cela
`Host::replaceable` : ces membres de la classe de l'objet global sont posés
sur l'objet global lui-même, et leur `set` y définit la propriété de données
sans appeler l'hôte (refusé si le script a rendu la propriété non
configurable). Les autres membres de la fenêtre restent sur son prototype
(écart déjà là, non corrigé : `document`, `self`, `frames`, `parent`, `top`,
`performance`, les gestionnaires `on…` ; `self`, `frames`, `parent` et `top`
sont `[Replaceable]` chez Chromium et en lecture seule ici). Un membre de
l'hôte appelé sur `undefined` ou `null` agit sur l'objet global, comme le
veut Web IDL, pour toutes les classes (sur une autre que la fenêtre, c'est
donc toujours « Illegal invocation »).

Les valeurs viennent de l'embarqueur : `nav_dom_js::Viewport` (largeur et
hauteur en pixels CSS, position de défilement du document, et
`devicePixelRatio` quand il le connaît), donné par `Page::set_viewport`
avant les scripts puis à chaque changement ; `nav-engine` le reçoit par
`PageLoader::with_viewport` et `Page::set_viewport`.

- `nav-cli` donne la fenêtre de `--width` × `--height`, défilée en haut, et
  `devicePixelRatio` 1 : l'image a un pixel par pixel CSS.
- `nav-viewer` donne la zone de la page divisée par le zoom, à chaque
  chargement (le fil de chargement prend la taille du moment, le nouveau
  document en haut), puis à chaque
  nouvelle mise en page (redimensionnement, zoom) et avant chaque clic, avec
  la position de défilement ; `devicePixelRatio` est le facteur d'échelle de
  la fenêtre à 100 %, et refusé à un autre zoom, dont Chromium calcule le
  rapport dans sa propre précision. Le défilement horizontal du document
  n'existe pas dans le visualiseur : `scrollX` vaut 0.
- La barre de défilement de Nav est peinte par-dessus la page et ne prend
  pas de place (`nav-engine`, `render_layout`) : la largeur mise en page est
  toute la fenêtre, et `innerWidth`, qui compte la barre chez Chromium, vaut
  donc la largeur donnée, dans les deux embarqueurs.

`resize` part de `Page::set_viewport` quand la taille change (pas la
première fois, pas pour un défilement), à la fenêtre, comme `load`. Le
moteur reprend alors le document et le restyle, comme après un clic, si la
fenêtre l'écoute. Chromium regroupe les changements par image ; Nav envoie
un `resize` par appel, et le visualiseur appelle une fois par mise en page.
Non fait, signalé : le visualiseur donne la position de défilement avant
de la borner à la nouvelle mise en page, si bien qu'un écouteur de
`resize` peut lire un `scrollY` que la mise en page réduira ensuite ;
`scroll` n'est jamais envoyé ; les minuteries ne tournent pas dans le
visualiseur après le chargement (déjà le cas avant).

**Microtâches entre écouteurs.** Un événement que l'embarqueur envoie
(`resize`, mais aussi les clics de l'utilisateur, `DOMContentLoaded` et
`load`) a ses écouteurs appelés sans script en dessous : HTML fait alors un
point de contrôle des microtâches après chacun. Nav ne les faisait qu'à la
fin de l'envoi ; `HostContext::run_microtasks` les fait désormais après
chaque écouteur d'un tel envoi (pas pour `dispatchEvent` ou `click()`
appelés par un script, ni pour un envoi imbriqué). Relevé avec `resize` ;
pour les clics, `DOMContentLoaded` et `load`, c'est la même règle de HTML,
non relevée à nouveau ici. Ce qui n'a pas pu être relevé est refusé : un
écouteur qui lève après avoir mis des microtâches en file (son exception
est-elle signalée avant ou après elles ?), et une exception ou un rejet non
traité dans ces microtâches (un second relevé, avec ces deux cas, n'a pas
eu lieu : l'onglet du navigateur intégré, caché, ne mettait plus à jour son
rendu, donc plus de `resize`). Un écouteur qui lève sans microtâche en
file est signalé et le suivant s'exécute ; un rejet sans microtâche reste
signalé à la fin de l'envoi, comme avant.

**Refusé.** Sans `Viewport` (une `Page` nue, les tests) : tous les membres
fournis ; `nav-js` seul les refuse aussi (`UNSUPPORTED_GLOBALS`, comme
`screen`, ce qui refuse aussi leur déclaration au niveau supérieur d'un
script). Une taille qui n'est pas un nombre entier de pixels CSS (le
visualiseur à 125 % avec une fenêtre de 1001 pixels) : `innerWidth` et
`innerHeight`, dont l'arrondi par Chromium n'est pas relevé.
`devicePixelRatio` quand l'embarqueur ne le donne pas. `outerWidth`,
`outerHeight`, `screenX`, `screenY`, `screenLeft`, `screenTop` (ajoutés à
la liste, qui ne les avait pas), `screen`, `visualViewport` : Nav n'a pas de
valeur honnête. `var` et les fonctions déclarées sur l'un de ces noms (déjà
refusés sur un accesseur propre de l'objet global), et `let`/`const` au
niveau supérieur ; lire le nom seul après `delete window.innerWidth`
(Chromium lève `ReferenceError`). Les écarts communs aux classes de l'hôte
(`toString`, `constructor`) restent.

Vérification : 16 cas calculés par Chromium dans `tests/data/viewport.tsv`
(`tests/data/gen-viewport.js` : valeurs, descripteurs, remplacements,
`delete`, receveurs, `resize` et ses microtâches), les valeurs données par
l'embarqueur (défilement, `devicePixelRatio`, `resize` qui change le
document), 27 refus et 2 refus du point de contrôle des microtâches, plus
le remplacement d'un membre rendu non configurable, dans les deux
interprètes ; `nav-js` seul, `nav-engine`
(restyle après `resize`) et `nav-cli` (`--width 640 --height 480`).

**`clientWidth` : conception, non faite.** `clientWidth` est la largeur de
la boîte de remplissage moins la barre de défilement, arrondie, au moment
où le script la demande. Relevé dans Chromium 156 (hors table) : un bloc de
`width: 100px`, `padding: 5px 7px`, `border: 3px` donne 114 × 30
(`offsetWidth` 120, `clientTop`/`clientLeft` 3) ; `display: none` et un
élément en ligne (`<span>`) donnent 0 ; la racine donne la fenêtre moins la
barre (285 pour 300 avec débordement), `body` 285 ; `width: 100.6px` en
`border-box` avec 2 px de bordure de chaque côté donne 97 (la boîte de
remplissage de 96,6 px arrondie). Ce qu'il faudrait :

- **Qui peut calculer.** La cascade et la mise en page demandent les
  feuilles de style compilées (`StyleProgram`), les images décodées, le
  moteur de texte et la fenêtre : `nav-engine` seul les a. Mais
  `Page::from_source_with_scripts` exécute les scripts *avant* `build`, qui
  charge les feuilles et les images : pendant les scripts du chargement,
  il n'y a encore aucune feuille d'auteur. Il faudrait d'abord charger les
  sous-ressources avant les scripts (ce que fait un navigateur : un script
  classique attend les feuilles qui le précèdent), un changement d'ordre du
  pipeline en soi.
- **Direction des dépendances.** `nav-dom-js` ne doit pas dépendre de
  `nav-layout` (elle reste un client du moteur, l'invariant 7 garde les
  scripts en option). La forme est un crochet fourni par l'embarqueur :

  ```rust
  /// Lays out `document` as the embedder would show it and answers for
  /// `node`; `None` when the node has no box.
  pub trait LayoutQuery: Send {
      fn boxes(&mut self, document: &nav_dom::Document, node: NodeId) -> Option<BoxMetrics>;
  }
  /// Rectangles as `[x, y, width, height]` in CSS pixels, so that
  /// nav-dom-js needs no type of nav-layout.
  pub struct BoxMetrics { pub border: [f32; 4], pub padding: [f32; 4], pub content: [f32; 4], pub scrollbar: (f32, f32) }
  ```

  donné à `Page::set_layout_query(Box<dyn LayoutQuery>)` ; `nav-engine`
  l'implémente avec son `StyleProgram`, ses images (en `Arc`), son
  `TextEngine` et la fenêtre (`Viewport`). Il doit être `Send` : le royaume
  vit sur son propre fil, avec sa propre copie du document.
- **Invalidation.** Le crochet garde la dernière mise en page avec une
  génération du document ; `nav-dom-js` incrémente la génération à chaque
  mutation (arbre, attributs, `textContent`, `innerHTML`…) et à chaque
  changement de `Viewport`. Une lecture refait cascade et mise en page
  complètes si la génération a changé : c'est la « mise en page forcée »
  de Chromium, mais entière (Nav ne sait pas encore invalider une partie,
  invariant 6), soit pour YouTube de l'ordre d'une cascade plus une mise en
  page à chaque lecture qui suit une mutation.
- **Réentrance.** La requête se fait depuis `Host::invoke`, sans emprunt du
  document tenu pendant l'appel au crochet (il reçoit une référence au
  document, pas au royaume) ; le crochet n'appelle pas de script.
- **Exactitude.** La valeur rendue est « ce que ce navigateur a mis en
  page » : la définition honnête, puisque la mise en page de Nav diffère de
  celle de Chromium sur bien des pages. Les cas d'oracle se limiteraient à
  ceux que CSS 2.1 fixe exactement (largeurs fixes, `padding`, `border`,
  `box-sizing`, `display: none`, en ligne), avec l'arrondi des unités de
  mise en page de Chromium (1/64 px) relevé à part ; la racine demanderait
  en plus le mode quirks et `display: none` sur la racine ; tableaux et
  éléments remplacés seraient refusés jusqu'à leur propre relevé.
- **Ce que cela ouvre.** `clientHeight`, `clientTop`/`clientLeft`,
  `offsetWidth`/`offsetHeight`/`offsetTop`/`offsetLeft`/`offsetParent`,
  `getBoundingClientRect`, `getClientRects`, `scrollWidth`/`scrollHeight`,
  et, avec le style calculé seul (sans mise en page), `getComputedStyle`.

Ce n'est pas petit : déplacer le chargement des sous-ressources avant les
scripts, un crochet `Send` qui porte la cascade et la mise en page,
l'invalidation par génération. `clientWidth` reste donc refusé.

### M6af — objets d'interface des classes de l'hôte (étape 6, reprise pour YouTube)

Les classes de l'hôte n'avaient pas d'objet d'interface : `typeof Document`
lisait `"undefined"` sans refus, `Object.prototype.toString.call(x)` et
`String(x)` donnaient `[object Object]`, `x.constructor` était `Object`, le
message d'une écriture en mode strict sur un accesseur sans `set` nommait
`#<Object>`, et `performance.interactionCount` ou
`performance.onresourcetimingbufferfull` lisaient `undefined`. Relevé dans
Chromium 156 (`156.0.8078.129`), sur une page vide servie en HTTP.

**Ce que fait Chromium.**

- Chaque interface a un objet d'interface, propriété propre de la fenêtre
  `{writable, configurable}` non énumérable : une fonction (`typeof`
  `"function"`), de `name` l'interface, de `length` 0 (1 pour `Event`,
  `UIEvent`, `MouseEvent`, `PointerEvent`), dont le `prototype` (ni
  modifiable, ni énumérable, ni configurable) est le prototype de ses
  objets, qui a en retour un `constructor` `{writable, configurable}` ;
  l'objet d'interface hérite de celui du parent (`Object.getPrototypeOf(HTMLElement) === Element`),
  ou de `Function.prototype` ; `Function.prototype.toString` donne
  `function Document() { [native code] }` ; `Symbol.hasInstance` n'est pas
  propre.
- Chaque prototype a un `Symbol.toStringTag` propre, le nom de l'interface,
  en lecture seule, non énumérable, configurable : `Object.prototype.toString`
  et `String(x)` le lisent par la chaîne (`[object HTMLElement]` pour
  `HTMLElement.prototype` et pour `Object.create(HTMLElement.prototype)`).
- Les constantes (`Node.ELEMENT_NODE`, `Event.AT_TARGET`, `Window.TEMPORARY`,
  celles de `HTMLMediaElement`, du SVG…) sont sur l'objet d'interface et sur
  le prototype, `{enumerable}` seulement.
- Appeler une interface sans constructeur lève `TypeError: Illegal
  constructor`, la construire `Failed to construct 'Node': Illegal
  constructor`. Les interfaces des éléments HTML (`[HTMLConstructor]`) et
  celles qui ont un constructeur lèvent à l'appel `Failed to construct 'X':
  Please use the 'new' operator, this DOM object constructor cannot be
  called as a function.` ; construire un élément HTML sans élément
  personnalisé lève `Illegal constructor`. Ont un constructeur :
  `EventTarget`, `Document`, `Text`, `Comment`, `Event`, `UIEvent`,
  `MouseEvent`, `PointerEvent` (et `Image`, constructeur nommé, M6ag).
- **L'interface dépend de l'objet, pas seulement de la classe de Nav** :
  `document` est un `HTMLDocument` (sous `Document`, sans membre propre),
  un `div` un `HTMLDivElement`, un `<svg>` un `SVGSVGElement` (sous
  `SVGGraphicsElement`), l'événement de `click()` un `PointerEvent`, et
  `MouseEvent` hérite d'`UIEvent`. Entre `Window.prototype` et
  `EventTarget.prototype` se tient `WindowProperties`, sans objet
  d'interface ni `constructor`, d'étiquette `WindowProperties`.
- `new Event(type, init)` : `type` par `ToString` (un symbole lève `Failed to
  construct 'Event': Cannot convert a Symbol value to a string`), puis le
  dictionnaire, `undefined` ou `null` pour rien, un objet (fonction et
  tableau compris) dont `bubbles`, `cancelable`, `composed` sont lus dans cet
  ordre, par `ToBoolean` ; un nombre, une chaîne, un booléen ou un symbole
  lève `The provided value is not of type 'EventInit'.` L'événement est
  initialisé, non sûr (`isTrusted` faux, aussi dans les écouteurs),
  `timeStamp` l'instant de sa création. `new Text(data)` et
  `new Comment(data)` : `data` absent ou `undefined` donne `""`, sinon
  `ToString` (`null` → `"null"`), un nœud détaché du document.
- `isTrusted` est une propriété propre de chaque événement
  (`[LegacyUnforgeable]`, accesseur sans `set`, énumérable, non
  configurable), absente d'`Event.prototype`, et de même `location` du
  document.
- Le message d'une écriture en mode strict sur un accesseur sans `set` nomme
  le **détenteur** de l'accesseur : `div.tagName = 1` donne `Cannot set
  property tagName of #<Element> which has only a getter`, et de même sur
  `Object.create(div)` ; `p.ELEMENT_NODE = 5` donne `… read only property
  'ELEMENT_NODE' of object '#<HTMLParagraphElement>'`.
- Le nom d'un élément HTML donne son interface par une table (`a` →
  `HTMLAnchorElement`, `listing` et `xmp` → `HTMLPreElement`, `layer`,
  `nolayer`, `b`, `nav`… → `HTMLElement`, `applet`, `blink`, `image`,
  `menuitem`, `portal`, `svg`, `math` → `HTMLUnknownElement`) ; hors table,
  un nom d'élément personnalisé valide donne `HTMLElement`, avec la règle
  assouplie de Chromium 156 : une minuscule ASCII d'abord, un tiret, pas de
  majuscule ASCII, hors des huit noms réservés (`annotation-xml`,
  `font-face`…) : `a-`, `a-é`, `a-;`, `a-:b`, `a.b-c` sont des `HTMLElement` ;
  `aé`, `a_b`, `a.b` des `HTMLUnknownElement`. En SVG, la casse compte
  (`feblend`, `SVG` sont des `SVGElement`).
- La fenêtre de Chromium a 1 225 propriétés propres, dont 960 interfaces.

**Mécanisme (`nav-js`).** `HostClass` gagne `interface` (`Interface::Hidden`,
`Illegal`, `Html` ou `Constructor(length)`), `constants`, `statics` (membres
statiques refusés) et `unforgeable` ; `Host` gagne `named_constructors`,
`construct(cx, nom, args)` et `refused_globals`. `host::install` fait les
prototypes dans l'ordre des parents (une classe peut désormais venir avant
son parent dans la liste), leur pose l'étiquette (`heap::define_string_tag`,
le seul chemin qui pose un symbole bien connu ; `refuse_protocol` refuse
toujours qu'un script en définisse), les constantes, puis un objet
d'interface par classe non cachée : une fonction `Callable::Host` dont le
membre est marqué interface, qui hérite de l'objet d'interface de l'ancêtre
le plus proche (`heap::set_function_parent`). Le royaume les pose sur l'objet
global avant les globaux refusés. Les trois exécutions passent par les
mêmes chemins : l'appel par `host::call` (qui lève l'erreur de
l'interface), la construction par `host::construct`, appelé par l'IR typé
(`exec`, dont le code natif hérite pour tout ce qui n'est pas numérique) et
par l'interprète de référence ; `heap::is_constructor_value` reconnaît ces
fonctions, si bien que `class X extends HTMLElement {}` se définit, et
construire une sous-classe est refusé. `Object.prototype.toString` et la
conversion des objets en chaîne lisent l'étiquette par la chaîne
(`heap::string_tag`) ; `Object.getOwnPropertyDescriptor` donne `name` et
`length` d'une fonction de l'hôte, `Object.getOwnPropertyNames` les noms
d'un objet d'interface ; le message d'un accesseur sans `set` nomme le
prototype de l'hôte qui le détient, et une écriture refusée sur un
prototype de l'hôte le nomme `#<Node>`.

**Ce que Nav fournit (`nav-dom-js`).** Les objets d'interface de toutes ses
classes, et des classes nouvelles pour être exact objet par objet :
`HTMLDocument`, `UIEvent`, `PointerEvent` (l'événement de `click()`),
`WindowProperties` (cachée), et les 148 interfaces `HTML…Element` et
`SVG…Element` de la fenêtre de Chromium (dont les abstraites
`HTMLMediaElement`, `SVGGraphicsElement`, `SVGGeometryElement`…), chacune
sous son parent. `src/interfaces.rs` donne pour chaque interface de
Chromium son parent, les membres propres de son prototype, ses constantes,
ses statiques et ce que font l'appel et la construction ; les noms des
éléments HTML et SVG qui ont une interface à eux ; les propriétés propres
de la fenêtre. Chaque classe fournit ce qu'elle fournissait, et **tous les
autres membres propres de Chromium sont refusés**, calculés par différence
au lieu des listes écrites à la main (ce qui ajoute `interactionCount` et
`onresourcetimingbufferfull` à `Performance`, `when` à `EventTarget`,
`ATTRIBUTE_NODE`… sont fournis comme constantes). L'élément prend la classe
de son nom (table, puis la règle des éléments personnalisés, sinon
`HTMLUnknownElement`) : `[object HTMLDivElement]`, jamais `[object
HTMLElement]` pour un `div`. Les membres que l'ancienne classe
`HTMLElement` refusait pour tous (`value`, `href`, `src`, `type`, `name`,
`checked`, `disabled`) ne sont plus sur `HTMLElement.prototype`, où
Chromium ne les a pas : `div.value` lit `undefined` comme dans Chromium, et
`a.href` est refusé par `HTMLAnchorElement`. De même les membres des
interfaces SVG sont sur l'interface qui les a. Constructeurs fournis :
`Event(type, init)`, `Text(data)`, `Comment(data)`. Les globaux de la
fenêtre de Chromium que ni le moteur ni le document n'ont (environ 900 :
`SpeechSynthesis`, `alert` hors de `Window`, `trustedTypes`…) sont refusés
sur l'objet global (`Host::refused_globals`), en lecture, en écriture et
par `typeof` ; `'X' in window` est vrai, comme dans Chromium. C'est un
refus nouveau là où un script lisait `undefined` et passait outre (YouTube :
`IntersectionObserverEntry`, `trustedTypes`), et `var` ou une fonction
déclarés au niveau supérieur sur l'un de ces noms sont refusés, comme sur
tout accesseur de l'objet global.

**Refusé.** Construire `EventTarget`, `Document`, `UIEvent`, `MouseEvent`,
`PointerEvent` ; construire une sous-classe d'une interface (éléments
personnalisés compris) ; `var` et les fonctions déclarées au niveau
supérieur sur le nom d'une interface (Chromium garde la propriété ou la
redéfinit ; `let` la masque, comme dans Chromium) ; les statiques
(`Document.parseHTML`, `HTMLScriptElement.supports`) ; supprimer
l'étiquette d'un prototype ; les autres symboles bien connus des prototypes
(`Symbol.unscopables`, la liste des symboles propres) ;
`Function.prototype[Symbol.hasInstance]`, comme avant ; `DOMException`.

**Écarts gardés.** Les membres de la fenêtre restent sur `Window.prototype`
(Chromium les a propres, M6ae) : la table compare les noms propres de
`Window.prototype` hors de ceux-là. Un membre refusé est un accesseur, même
là où Chromium a une méthode ou une donnée (déjà le cas). `UNSUPPORTED_GLOBALS`
garde les noms désormais fournis (`Event`, `Node`, `Element`, `HTMLElement`,
`EventTarget`, `PerformanceTiming`, `SVGElement`, `MathMLElement`,
`Image`) : dans une page, l'objet global les a et ils se lisent ; la liste
ne joue plus que pour un royaume sans hôte (où `typeof Event` doit rester
refusé : Node l'a, une page aussi) et pour refuser leur déclaration au
niveau supérieur, même par `let`.

**Coût.** Une page fait désormais environ 5 500 objets au démarrage
(prototypes, objets d'interface, deux fonctions par membre refusé, une par
global refusé) ; les tests qui plafonnaient une page à 3 000 objets pour
vérifier que 5 000 événements ne s'accumulent pas la plafonnent à 9 000.

Vérification : 37 cas calculés par Chromium dans `tests/data/interfaces.tsv`
(`tests/data/gen-interfaces.js` : chaque interface, ses descripteurs, ses
constantes, ses statiques, les erreurs d'appel et de construction, la liste
triée des noms propres de son prototype ; ce que disent d'eux-mêmes les
éléments de 150 noms HTML et 77 noms SVG, les nœuds analysés, les
événements, `performance` ; les constructeurs et leurs dictionnaires ; les
messages qui nomment le détenteur ; `instanceof`), et 31 refus, dans les deux
interprètes ; une ligne relève les propriétés propres de `document`, des
événements, d'un élément, de `performance` et de `timing` (`location` du
document, refusé, y est propre comme dans Chromium, alors que l'ancienne
liste le refusait sur `Document.prototype`). Changé dans les tests existants : `typeof PerformanceTiming`,
`instanceof PerformanceTiming`, `typeof SVGElement`, `typeof MathMLElement`,
`document.body[Symbol.toStringTag]`, `window[Symbol.toStringTag]` et
`Symbol.toStringTag in document` ne sont plus refusés ; les membres des
interfaces SVG sont cherchés sur l'interface qui les a, non plus sur `g`, et
sont refusés par l'accesseur de ce prototype, ou sont des constantes ; deux
tests plafonnent une page à 9 000 objets au lieu de 3 000. Des listes
écrites à la main, seuls ont disparu `location` de `Document` (désormais
propre à l'objet) et `value`, `checked`, `disabled`, `href`, `src`, `type`,
`name` d'`HTMLElement`, absents de son prototype chez Chromium. Les listes
de noms d'éléments HTML et SVG essayés sont écrites à la main, puis
vérifiées par l'oracle ; un nom que Chromium connaîtrait et qu'elles
oublient prendrait la règle des éléments personnalisés.

### M6ag — `Image`, et ce que demanderait le chargement des images (étape 6, reprise pour YouTube)

Un script de YouTube s'arrêtait sur le global `Image`. Relevé dans Chromium
156 (`156.0.8078.129`), sur une page vide servie en HTTP.

**Le constructeur nommé.** `Image` est une propriété propre de la fenêtre
`{writable, configurable}`, une fonction de `name` `Image` et de `length` 0,
qui hérite de `Function.prototype` (et non d'`HTMLImageElement`), dont le
`prototype` (fixe) est `HTMLImageElement.prototype` ; ce prototype a pour
`constructor` `HTMLImageElement`, et `Image !== HTMLImageElement`.
`Image()` sans `new` lève `TypeError: Failed to construct 'Image': Please
use the 'new' operator, this DOM object constructor cannot be called as a
function.` `new Image(width, height)` fait un `img` détaché du document
(`tagName` `IMG`, `localName` `img`, espace HTML, `parentNode` `null`,
`[object HTMLImageElement]`, `instanceof Image` vrai), avec un attribut
`width`, puis `height`, pour chaque argument donné ; un `undefined` final
n'est pas un argument (`new Image(4, undefined)` n'a pas de `height`), un
`undefined` suivi d'un autre argument, même au-delà du second, vaut 0
(`new Image(undefined, undefined, 3)` a deux attributs à 0). Chaque argument passe par `ToNumber`,
dans l'ordre, puis l'`unsigned long` de Web IDL (troncature, modulo 2^32,
`NaN` et les infinis à 0) et la règle de HTML des `unsigned long` reflétés :
au-delà de 2^31 − 1, l'attribut vaut 0 (`-1`, `2^31`, `4294967295`, `1e21`
donnent `"0"`, `2^32 + 3` donne `"3"`, `5.7` `"5"`, `" 3 "` `"3"`, `"0x10"`
`"16"`, `null`, `false`, `[]` `"0"`, `true` `"1"`) ; un symbole lève `Failed
to construct 'Image': Cannot convert a Symbol value to a number`, et une
exception du premier arrête avant le second. Ajouté au document, il
s'écrit `<img width="3" height="4">`.

Nav fournit ce constructeur (`Host::named_constructors`, M6af), avec ces
conversions et les attributs, l'élément étant fait comme ceux de
`createElement('img')`.

**Ce que fait Chromium ensuite.** Relevé dans des cadres `srcdoc`, sur une
image GIF de 1 × 1 servie par le même serveur, une absente (404) et une
servie après 0,5 s :

- `new Image()` : `complete` vrai, `naturalWidth` 0. Après `src = url`,
  `complete` devient faux, la requête part aussitôt, et l'image détachée
  reçoit plus tard `load` (`complete` vrai, `naturalWidth` et
  `naturalHeight` 1) ou `error` (404 : `Event` `error`, sans remontée,
  `complete` vrai, `naturalWidth` 0). Un événement sûr, `Event`, sans
  `bubbles` ni `cancelable`.
- Une image faite pendant l'analyse retarde `load` de la fenêtre :
  `DOMContentLoaded`, puis `load` de l'image, puis `load` de la fenêtre ; de
  même pour un `<img>` du document servi lentement, `complete` faux pendant
  le script qui le suit.
- Deux `src` de suite ne donnent qu'un `load`, celui du second.
- `decode()` rend une promesse, résolue une fois l'image décodée.

**Ce que fait Nav aujourd'hui.** `nav-engine` exécute les scripts dans la
page `nav-dom-js` avant `build`, qui charge ensuite les feuilles et les
images du document laissé par les scripts (`load_subresources`) ; il envoie
`DOMContentLoaded` puis `load` à la fenêtre aussitôt après les scripts.
Rien ne charge une image pour un script, et aucun `load` ni `error` n'est
jamais envoyé à un `<img>`, du document ou non : jusqu'ici, `img.onload = f`
et `img.addEventListener('load', f)` étaient acceptés et `f` ne venait
jamais, un écart silencieux.

**La ligne tracée.** Est refusé ce dont un script pourrait observer que
Nav le fait autrement :

- `src`, `srcset`, `currentSrc`, `complete`, `naturalWidth`,
  `naturalHeight`, `width`, `height` (lus comme propriétés : ils dépendent
  du chargement et de la mise en page), `decode()` : tous les membres
  d'`HTMLImageElement`, comme M6af les refuse déjà. Écrire `src` est refusé
  et non ignoré : l'écriture déclenche une requête dans Chromium (un pixel
  de suivi la fait sans rien écouter) ; Nav ne la ferait pas, et un script
  qui lit ensuite `complete` verrait la différence.
- Écouter `load` ou `error` sur un `img` : `addEventListener` et les
  gestionnaires `onload`/`onerror` (les poser ; les lire, les ôter et les
  remettre à `null` restent permis), pour les images du document aussi,
  puisque Nav n'envoie jamais ces événements. C'est un refus nouveau sur
  des scripts qui allaient plus loin en silence.
- `setAttribute('src', …)` reste permis, comme toute écriture d'attribut :
  sans écouteur ni lecture de l'état, un script ne voit pas la différence ;
  seul le réseau la verrait (Nav ne charge pas l'image).

**Conception du chargement, non faite.** Ce qu'il faudrait pour fournir
`src`, les événements et l'état :

- **Qui charge.** `nav-dom-js` ne fait pas de réseau. La page recevrait de
  l'embarqueur un chargeur `Send` (`Page::set_image_loader(Box<dyn
  ImageLoader>)`) qui prend une URL déjà résolue et rend, plus tard, les
  dimensions décodées ou l'échec : `nav-engine` l'implémente avec son
  `Fetcher` et le décodage de `subresources.rs`, sur son fil de réseau, en
  partageant le cache des images que `build` chargera ensuite.
- **URL.** `src` se résout contre l'URL de base du document, que la page ne
  connaît pas encore : l'embarqueur la donne avec le chargeur.
- **État.** Par élément : l'URL demandée, une génération (chaque `src`
  l'avance, seule la dernière réponse compte : un seul `load` pour deux
  `src`), `complete`, `naturalWidth`/`naturalHeight`. `complete` est vrai
  sans `src`, faux pendant la requête.
- **Événements et ordre.** Une réponse devient une tâche de la boucle de
  la page, qui envoie `load` ou `error` (`Event` sûr, sans remontée) à
  l'élément. Les requêtes partie pendant l'analyse retardent `load` de la
  fenêtre : l'embarqueur n'envoie `load` qu'une fois elles finies, ce qui
  change `scripts.rs`, qui l'envoie aujourd'hui tout de suite. Les images du
  document doivent alors passer par le même chemin, sinon un `<img>` du
  document garde le refus.
- **Horloge.** Les réponses viennent dans le temps réel, alors que
  l'horloge du royaume est virtuelle (M6r) : leurs tâches s'entrelacent
  avec les minuteries dans un ordre que la table de l'oracle ne peut pas
  fixer, sauf à donner aux réponses un instant virtuel (l'instant de la
  demande, par exemple), ce qui est un choix, à documenter et à tester sous
  l'horloge virtuelle.
- **`decode()`** : une promesse de l'hôte, que `nav-js` ne sait pas encore
  rendre depuis l'hôte.

Ce n'est pas petit (un chargeur de l'embarqueur, des tâches de l'hôte dans
la boucle du royaume, le report de `load` de la fenêtre, les images du
document sur le même chemin) : tout cela reste refusé.

Vérification : 5 cas calculés par Chromium dans `tests/data/image.tsv`
(`tests/data/gen-image.js` : le constructeur et ses descripteurs, l'élément
fait, 24 listes d'arguments, l'ordre des conversions et leurs erreurs,
l'élément ajouté au document) et 17 refus, plus les écouteurs d'autres
événements et l'ôtement, permis, dans les deux interprètes.

### M6ah — `visibilityState`, `hidden` et `navigator` (étape 6, reprise pour YouTube)

Deux scripts de YouTube s'arrêtaient, l'un sur `visibilityState` du
document, l'autre sur `navigator` de la fenêtre. Relevé dans Chromium 156,
sur une page vide servie en HTTP et affichée, chaque cas dans un cadre
`srcdoc`, qui a la visibilité de la page qui le contient.

**Ce que fait Chromium.**

- `visibilityState`, `hidden` et les anciens `webkitVisibilityState` et
  `webkitHidden` sont des accesseurs de `Document.prototype` (`get` seul, de
  longueur 0, énumérables, configurables), ni propres au document, ni sur
  `HTMLDocument.prototype`, absents de la fenêtre. Dans une page affichée,
  ils valent `"visible"`, `false`, `"visible"`, `false`.
- Les écrire est ignoré hors du mode strict et lève en mode strict
  `TypeError: Cannot set property hidden of #<Document> which has only a
  getter`. Le `get` appelé sur `{}`, la fenêtre, `document.body`,
  `undefined` ou `null` lève `TypeError: Illegal invocation`.
- `onvisibilitychange` est un gestionnaire de `Document.prototype` (`get` et
  `set`), `null` au départ, que n'ont ni la fenêtre
  (`window.onvisibilitychange` est `undefined`) ni les éléments. Un
  `visibilitychange` envoyé par un script va au gestionnaire puis aux
  écouteurs du document (`eventPhase` 2, `isTrusted` faux), puis à la
  fenêtre s'il remonte. Une page qui reste affichée n'en reçoit aucun de
  lui-même (200 ms d'attente).
- `Navigator` est une interface sans parent (son objet hérite de
  `Function.prototype`, son prototype d'`Object.prototype`), de `length` 0,
  qu'on ne peut ni appeler ni construire (`Illegal constructor`) ; son
  prototype a 80 membres propres, plus `constructor`.
- `navigator` est un seul objet, le même par `window`, `self` et
  `globalThis`, `[object Navigator]`, sans propriété propre. Le `navigator`
  de la fenêtre n'a pas de `set` : `navigator = 1` est ignoré hors du mode
  strict, et lève en mode strict `Cannot set property navigator of
  #<Window> which has only a getter`.
- `appCodeName`, `appName`, `appVersion`, `product`, `productSub`,
  `userAgent`, `vendorSub`, `platform`, `onLine`, `cookieEnabled`,
  `webdriver`, `pdfViewerEnabled` et `doNotTrack` sont des accesseurs de
  `Navigator.prototype` (`get` seul, de longueur 0, énumérables,
  configurables) ; `javaEnabled` y est une méthode (donnée modifiable,
  énumérable, configurable). Écrire un accesseur est ignoré hors du mode
  strict et lève en mode strict ; écrire `javaEnabled` sur `navigator` y
  pose une propriété propre ; `delete navigator.userAgent` rend `true` sans
  rien changer, `delete Navigator.prototype.vendorSub` l'enlève. Appelés
  sur un autre objet (`{}`, `document`, la fenêtre, `undefined`, `null`,
  `Object.create(Navigator.prototype)`), les `get` et `javaEnabled` lèvent
  `Illegal invocation`.
- Les chaînes que fixe HTML pour le mode de compatibilité de Chrome :
  `appCodeName` `"Mozilla"`, `appName` `"Netscape"`, `product` `"Gecko"`,
  `productSub` `"20030107"`, `vendorSub` `""`. `userAgent` commence par
  `Mozilla/5.0 (` et `appVersion` est `userAgent` sans son préfixe
  `Mozilla/`. `webdriver` vaut `false`, `doNotTrack` `null`, `javaEnabled()`
  `false` (avec ou sans arguments) ; `platform` est une chaîne, `onLine`,
  `cookieEnabled` et `pdfViewerEnabled` des booléens.
- La chaîne de l'agent, `platform`, `onLine`, `cookieEnabled`,
  `pdfViewerEnabled`, les langues, le nombre de processeurs, la mémoire
  dépendent du navigateur, de la machine ou de ses réglages : la table ne
  relève pas leurs valeurs.

**Ce que Nav fournit : la visibilité.** `visibilityState`, `hidden`,
`webkitVisibilityState` et `webkitHidden` sur `Document.prototype`, comme
dans Chromium. La valeur vient de l'embarqueur : `nav_dom_js::Visibility`
(`Visible` ou `Hidden`), donnée par `Page::set_visibility` avant les
scripts ; `nav-engine` la reçoit par `PageLoader::with_visibility`. HTML
tire la visibilité d'un document de l'état de visibilité du système, que le
navigateur détermine : c'est ce que dit l'embarqueur, qui seul sait si la
page est montrée. Elle est **fixe pour la vie de la page** : Nav n'envoie
aucun `visibilitychange`, si bien que redonner la même visibilité ne change
rien et qu'en donner une autre est refusé, plutôt que changé en silence.
`onvisibilitychange` était déjà un gestionnaire du document (M6ab).

- `nav-cli` donne `Visible` : la page est rendue pour l'image du début à la
  fin, ses scripts compris.
- `nav-viewer` donne `Visible` quand la fenêtre n'est pas réduite au début
  du chargement (`Window::is_minimized` de winit) ; sinon, et quand le
  système ne sait pas le dire (Wayland), il ne donne rien, et les quatre
  membres sont refusés. Après le chargement, les scripts ne tournent que
  pour un clic ou un `resize`, qui ne viennent pas d'une fenêtre réduite
  (le visualiseur ne peint ni ne met en page une fenêtre de taille nulle,
  ce que serait, non relevé, une fenêtre réduite sous Windows). Non fait,
  signalé : une fenêtre
  réduite pendant le chargement, ou couverte par d'autres sans être réduite
  (winit ne signale pas l'occultation sous Windows), reste « visible ».

**Ce que Nav fournit : `navigator`.** Une classe `Navigator`, sans parent,
dont l'objet d'interface ne s'appelle ni ne se construit, et `navigator` sur
la fenêtre, un seul objet pour la vie de la page. Ses membres, chacun d'une
valeur que Nav peut tenir :

- les chaînes que fixe HTML dans le mode de Chrome, celui de Chromium :
  `appCodeName`, `appName`, `product`, `productSub`, `vendorSub` ;
- ce qu'est Nav : `webdriver` `false` (aucun pilote WebDriver),
  `pdfViewerEnabled` `false` (Nav n'affiche pas les PDF), `doNotTrack`
  `null` (`nav-net` n'envoie pas d'en-tête `DNT`), `javaEnabled()` `false` ;
- `platform` `"Win32"` sous Windows, la valeur de Chromium sous Windows,
  en 64 bits aussi (la table n'en relève que le type) ; refusé ailleurs, où
  la valeur de Chromium n'est pas relevée ;
- ce que l'embarqueur dit du navigateur, `nav_dom_js::Navigator`, donné par
  `Page::set_navigator` avant les scripts. `userAgent` est l'en-tête
  `User-Agent` que le navigateur envoie, et `appVersion` le même sans son
  préfixe `Mozilla/` (la règle de HTML pour le mode de Chrome) ; `onLine`
  dit si le chargement peut atteindre le réseau (HTML : faux quand le
  navigateur ne contactera pas le réseau si un script demande une page
  distante) ; `cookieEnabled` si un cookie posé serait gardé.

`nav-engine` décrit toujours le navigateur, d'après le `Fetcher` qui charge
la page : `userAgent` est `USER_AGENT` de `nav-net`, désormais public,
l'en-tête qu'il envoie à chaque requête HTTP (`Mozilla/5.0 (compatible;
Nav/` suivi de la version de `nav-net`, aujourd'hui `0.1.0`, puis `)`,
qui ne nomme aucun autre navigateur) ; `onLine` est
`Fetcher::is_online` (faux pour `PageLoader::offline`, donc pour un fichier
ouvert par `nav-cli`) ; `cookieEnabled` est faux, `nav-net` ne gardant
aucun cookie. Une `Page` nue (les tests) ne décrit rien.

**Refusé.** Sans visibilité de l'embarqueur (`Page` nue, visualiseur réduit
ou sous Wayland) : les quatre membres de la visibilité. Une autre visibilité
que la première (`visibilitychange` n'est pas envoyé). Sans description du
navigateur : `userAgent`, `appVersion`, `onLine`, `cookieEnabled` ;
`appVersion` quand l'agent donné ne commence pas par `Mozilla/`. Les 66
autres membres de `Navigator` chez Chromium, par différence (M6af) :
`vendor` (qui sépare les modes de Chrome et de WebKit, et nommerait un
autre éditeur), `language` et `languages` (`nav-net` n'envoie pas
d'`Accept-Language` avec lequel s'accorder), `hardwareConcurrency`,
`deviceMemory`, `maxTouchPoints`, `userAgentData`, `plugins`, `mimeTypes`,
`connection`, `userActivation`, `scheduling`, `serviceWorker`,
`clipboard`, `mediaDevices`, `geolocation`, `storage`, `permissions`,
`sendBeacon`, `vibrate`, `getGamepads`… ; `platform` hors de Windows ;
`clientInformation`, global refusé (M6af) ; `prerendering` et
`wasDiscarded` du document, comme avant.

**Écarts gardés.** `navigator` reste sur `Window.prototype`, comme les
autres membres de la fenêtre que M6ae n'a pas rendus propres (Chromium l'a
propre) : la table n'en relève que `'navigator' in window` et le message
d'une écriture en mode strict, qui nomme `#<Window>` dans les deux.
`Page::set_navigator` accepte une seconde description, sans envoyer
`online` ni `offline` : les embarqueurs ne la donnent qu'une fois, avant les
scripts. `onLine` est vrai pour tout chargeur en ligne, même sur une
machine sans réseau, où Chromium dirait faux (non relevé) : HTML le permet tant que le
navigateur ne sait pas qu'une requête échouerait, et Nav ne le sait pas.

Vérification : 6 cas calculés par Chromium dans `tests/data/visibility.tsv`
(`tests/data/gen-visibility.js` : les valeurs dans une page affichée, les
descripteurs, les receveurs, les écritures, `onvisibilitychange` et un
`visibilitychange` envoyé par un script, aucun envoi de lui-même) et 6 dans
`tests/data/navigator.tsv` (`tests/data/gen-navigator.js` : l'interface et
la liste triée des noms propres de son prototype, l'objet `navigator`, les
chaînes fixées par HTML et le lien entre `appVersion` et `userAgent`, les
descripteurs des membres fournis, écritures et suppressions, receveurs),
dans une page visible, en ligne, sans cookies gardés (la seconde lit le
type de `platform`, refusé hors de Windows : elle ne passe que sous
Windows) ; les valeurs données
par l'embarqueur (page cachée, autre agent, hors ligne, cookies gardés), la
même visibilité redonnée et une autre refusée, `platform` ; 34 refus, dans
les deux interprètes. `nav-net` : l'en-tête `User-Agent` d'une requête est
`USER_AGENT`, sans `Accept-Language`, `DNT` ni `Cookie`. `nav-engine` :
`userAgent` est l'en-tête envoyé, `onLine` suit le chargeur, le document
refuse `hidden` sans visibilité. `nav-cli` : page visible, hors ligne pour
un fichier.

### M6ai — chaînes UTF-16 et demi-paires (étape 4, reprise pour YouTube)

Une chaîne JavaScript est une suite d'unités UTF-16 et peut tenir une
demi-paire seule : une unité de `\uD800`–`\uDFFF` sans sa moitié. Le
moteur range ses chaînes en UTF-8 (`JsValue::String(Arc<str>)`), qui ne
peut pas en tenir ; le lexeur refusait donc tout littéral qui en a une.
Cela arrêtait YouTube : la détection du sens d'écriture de la bibliothèque
Closure bâtit ses expressions régulières à partir de littéraux comme
`"\u2c00-\ud801\ud804-\ud839\ud83c-\udbff"`
(`RegExp("[" + plages + "]")`), puis les essaie sur du texte, sans `u`,
donc unité par unité : une classe aux plages de demi-paires reconnaît
séparément chaque moitié d'un caractère astral.

**Représentation choisie : deux formes, une seule par chaîne.**

- Une chaîne bien formée, c'est-à-dire sans demi-paire seule (presque
  toutes), reste `JsValue::String(Arc<str>)`, inchangée : mêmes octets,
  mêmes chemins courts.
- Une chaîne mal formée prend une forme à part,
  `JsValue::IllFormed(Arc<[u16]>)` : ses unités UTF-16, dont au moins une
  demi-paire seule. La forme est canonique : toute chaîne faite d'unités
  passe par `value::from_units`, qui rend la forme UTF-8 dès que les unités
  sont bien formées. Deux chaînes égales ont donc la même forme : `===`, les
  clés de `Map` et le cache des expressions régulières comparent une forme
  à elle-même, et deux formes différentes ne sont jamais égales.
- Les deux formes sont du type `string` (`Kind::String`) pour l'inférence ;
  seuls les endroits qui lisent le contenu les distinguent.

Pourquoi pas un seul type de chaîne (WTF-8 ou UTF-16 partout) : il faudrait
changer le type de toutes les chaînes du moteur, que quelque 200 endroits
lisent comme `&str`, et chaque opération sur une chaîne ordinaire paierait
une vérification ou une conversion. Avec une forme à part, les chaînes
ordinaires ne paient rien : la variante ne grossit pas `JsValue` (sa charge
est un pointeur large, comme `Arc<str>`, ce qu'une assertion vérifie à la
compilation) et les chemins de deux chaînes UTF-8 (`+`, `===`,
comparaisons, propriétés) sont ceux d'avant ; les `match` gagnent un bras.
Surtout, ce qui ne connaît pas la nouvelle forme la refuse au lieu de se
tromper : `value::to_js_string`, par où passent toutes les fonctions
intégrées qui veulent un `&str`, rend `Unsupported` pour une chaîne mal
formée ; seules les opérations revues une à une lisent les unités.

Pourquoi UTF-16 plutôt que WTF-8 pour la forme rare : la longueur et
l'indexation sont en temps constant, et le moteur d'expressions régulières
(M6o) cherche déjà dans des unités UTF-16 : une chaîne mal formée s'y
cherche sans conversion.

La concaténation de deux chaînes UTF-8 reste UTF-8, sans rien vérifier.
Une demi-paire ne peut se refermer qu'entre deux chaînes mal formées (une
chaîne bien formée ne finit pas par une moitié haute seule et ne commence
pas par une moitié basse seule) : `"\ud83d" + "\ude00"` rend la forme UTF-8
de `"😀"`, égale à `"😀"` comme dans V8.

Les constantes du programme sont des `Value` : l'énumération publique gagne
une variante, `Value::IllFormedString(Arc<[u16]>)`, qui s'affiche comme
`JSON.stringify` l'écrit (`"\ud801"`). L'interface de l'hôte (`HostValue`)
ne change pas : une chaîne mal formée qui irait vers l'hôte est refusée.
La sortie de `console.log` suit ce que Node.js écrit sur sa sortie standard
en UTF-8 : une demi-paire seule y devient U+FFFD ; l'inspection d'une
chaîne dans un tableau ou un objet l'échappe comme `util.inspect`
(`[ '\ud801' ]`).

**Chaînes (première partie).** Ajouté, exactement comme V8 :

- les littéraux : le lexeur lit chaque échappement `\u` (et `\u{…}`) comme
  une unité, et vérifie les unités une fois la chaîne lue : deux
  échappements qui écrivent les deux moitiés d'une paire font le
  caractère, une moitié seule reste seule ; de même dans les gabarits ;
- `String.fromCharCode` de demi-paires, la concaténation (`+`, `+=`,
  gabarits, `concat`) où deux moitiés font une paire, l'interpréteur typé
  compris (`Concat` garde son chemin pour deux chaînes UTF-8) ;
- `length`, `s[i]`, `charAt`, `charCodeAt`, `codePointAt`, `at`, `slice`,
  `substring`, `substr` qui coupent une paire, `split` (séparateur chaîne),
  `indexOf`, `lastIndexOf`, `includes`, `startsWith`, `endsWith`, `padStart`,
  `padEnd`, `repeat` (les moitiés des bords se rejoignent d'une copie à
  l'autre), `trim`, `trimStart`, `trimEnd`, `replace`/`replaceAll` d'un motif
  chaîne, `toString`, `valueOf`, `String(s)` ;
- `isWellFormed` et `toWellFormed` (chaque demi-paire seule devient U+FFFD) ;
- `===`, `==` (une chaîne mal formée vaut `NaN` en nombre), `<` et ses
  frères par unités, `switch`, le tri par défaut de `sort` ;
- l'itération par points de code (`for…of`, `...`, `Array.from`,
  déstructuration) : une demi-paire seule est un point de code à elle ;
  `Object.keys`/`entries`/`values`, `for…in`, `{...s}` sur une telle chaîne ;
- les clés de `Map` et de `Set` ;
- `JSON.stringify` bien formé (`"\ud801"` échappé) et `JSON.parse` d'un
  échappement de demi-paire ; l'écart de `JSON.stringify` compte enfin dix
  unités, et non dix caractères ;
- `console.log` (U+FFFD en sortie, échappement à l'inspection, `%s`, `%j`) ;
- `encodeURI` et `encodeURIComponent`, nouveaux : `%XX` des octets UTF-8 de
  chaque point de code hors de l'ensemble non échappé, `URIError: URI
  malformed` pour une demi-paire seule.

Refusé, sans réponse fausse : une clé de propriété qui a une demi-paire
seule (`o["\ud801"]`, `{"\ud801": 1}`, `in`, la liste de `JSON.stringify`,
une clé de `JSON.parse`) ; ce qui veut la chaîne en UTF-8 : `toUpperCase`,
`toLowerCase` (les règles de casse, le sigma final, sont à vérifier pour
une moitié seule), `normalize`, `localeCompare`, `parseInt`, `parseFloat`,
`new Date(s)`, `new Error(s)`, `Symbol(s)`, l'écart de `JSON.stringify` ; un
message d'erreur qui montrerait une telle chaîne (`"\ud801".f()`, `throw`
d'une telle chaîne non attrapée, l'affectation stricte à une propriété d'une
telle chaîne) : le texte d'une expression citée par une erreur porte une
marque (`UNPRINTABLE`), et `Error::new` fait d'une exception qui la contient
un refus.

**Tableaux.** `join`, `toString` et la conversion d'un tableau (`"" + a`,
`String(a)`) acceptent des éléments et un séparateur mal formés :
`heap::Joined` accumule en UTF-8 et ne passe aux unités qu'à la première
partie mal formée ; le résultat prend sa forme canonique (`["\ud83d",
"\ude00"].join("")` est la paire).

**Expressions régulières.** Le moteur de M6o cherchait déjà dans des unités
UTF-16 : sans `u`, une classe de demi-paires reconnaît chaque moitié d'un
caractère astral ; il manquait des chaînes pour porter les motifs et les
résultats. Ajouté :

- un motif fait d'une chaîne mal formée (`new RegExp(s)`, `RegExp(s)`,
  `match`, `search`, `matchAll` d'une chaîne) : `regexp::Source` porte le
  texte du motif, UTF-8 ou unités, le cache des motifs compilés le compare
  tel quel, et l'analyseur lit les unités (sans `u`) ou les points de code
  où une demi-paire seule compte pour un (avec `u`) ; `source` l'échappe
  comme V8 (`/`, fins de ligne) ; `toString` le rend ;
- un sujet mal formé pour `exec`, `test`, `match`, `matchAll`, `replace`,
  `replaceAll`, `search`, `split`, et des résultats (correspondances,
  groupes, `input`, morceaux de `split`, arguments d'une fonction de
  remplacement) qui coupent une paire ; `lastIndex` et les indices comptent
  des unités ; `$<nom>` d'un nom mal formé ne désigne aucun groupe ;
- `RegExp.escape` d'une chaîne mal formée (`\ud801` pour chaque moitié
  seule).

Avec `u`, V8 s'écarte de la norme, et le moteur le suit : la recherche
avance d'une unité à la fois (`UnanchoredAdvance` de V8), si bien qu'une
correspondance peut commencer au milieu d'une paire ; rien ne s'y lit (V8
n'accepte une moitié basse seule que si aucune moitié haute ne la précède,
et une moitié haute seule que si aucune basse ne la suit), mais une
assertion ou une correspondance vide y tient : `/\B/u.exec("b😀")` trouve
l'indice 2, `"b😀".split(/\B/u)` coupe la paire. Un `lastIndex` au milieu
d'une paire part de la paire, puis, collant (`y`), du milieu
(`OptionallyStepBackToLeadSurrogate`). Le lecteur du moteur rend donc
« aucun caractère » au milieu d'une paire avec `u`, et la boucle de recherche
avance d'une unité. Une erreur de syntaxe d'un motif mal formé est refusée :
le message de V8 montre le motif.

Refusé : la conversion d'une expression régulière mal formée en chaîne
autrement que par `toString` (`String(re)`, `"" + re`, `console.log(re)`),
des drapeaux mal formés.

**Le cas de YouTube.** Le script principal de YouTube écrit la détection du
sens d'écriture de Closure en un littéral :
`RegExp("^[^A-Za-z…\u2c00-\ud801\ud804-\ud839\ud83c-\udbff…]*[…\ud802-\ud803\ud83a-\ud83b…]")`.
Le lexeur le refusait (« lone surrogates are not supported ») : tout le
script s'arrêtait là, avant même l'analyse. Le lexeur l'accepte désormais ;
ce script s'arrête maintenant à l'analyse, sur une fonction génératrice
(autre étape). Les cas de l'oracle reprennent `goog.i18n.bidi` : les
classes `ltrChars` et `rtlChars` (chaînes de demi-paires concaténées), les
six expressions régulières qui en sont faites, `estimateDirection`, et le
littéral de YouTube tel quel, essayés sur de l'ASCII, du texte accentué, de
l'hébreu, de l'arabe, des emoji, des caractères astraux de droite à gauche
(U+10800, adlam) et des demi-paires seules.

Vérification : 400 cas calculés par Node.js 24 (`tests/data/gen-surrogates.js`)
et 400 programmes aléatoires (`tests/data/gen-surrogate-programs.js` : motifs
de demi-paires, écrits en échappements ou en unités, avec ou sans `u`, sur
des chaînes à demi-paires seules et à paires), dans les trois exécutions,
et 37 refus (`tests/surrogates.rs`), plus un test de l'hôte (`tests/host.rs` :
le refus, et les poignées des arguments précédents rendues aussitôt) ;
hors de la suite, 16 000 programmes aléatoires de plus (deux graines du
nouveau générateur, une de `gen-regexp-programs.js`) sans écart. Les tables
existantes restent vertes ; sept refus d'autres tests (`compile.rs`,
`objects.rs`, `regexp.rs`) sont devenus des réponses, déplacées dans la
table, et le test de fuites qui refusait au milieu d'un remplacement refuse
autre chose.

Mesures (`nav-js bench --runs 7`, trois passes alternées avec le commit de
départ, médianes) : IR typé de −5 % à +1 %, dans le bruit ; code natif
inchangé (`fib` 0,45 → 0,44 ms, `numeric-loop` 2,5 → 2,5 ms, `collatz` 1,6 →
1,6 ms) ; interprète de référence de 0 à 10 % plus rapide (`fib` 53,2 →
48,0 ms, `numeric-loop` 90,0 → 82,6 ms, `emitter` 182,6 → 168,9 ms) : `+`
et les comparaisons de deux nombres y prennent désormais un chemin court,
avant `ToPrimitive`. Une première mesure montrait l'IR typé 4 à 5 % plus
lent sur les charges de chaînes (`dream-add`, `collections`, `markup`) : la
concaténation typée passait par `concat_values` ; elle reprend le chemin
d'avant pour deux chaînes UTF-8 (le reste hors ligne, `concat_rare`), de même
que `ToString` d'un nombre.

### M6aj — `trustedTypes` (étape 6, reprise pour YouTube)

Un script de YouTube lit `globalThis.trustedTypes` et appelle
`createPolicy`. Relevé dans Chromium 156, sur une page vide servie en HTTP,
chaque cas dans un cadre `srcdoc`.

**Ce que fait Chromium sans politique qui les exige.**

- Cinq interfaces sans parent, qu'on ne peut ni appeler ni construire
  (`Illegal constructor`) : `TrustedTypePolicyFactory` (`createPolicy`,
  `isHTML`, `isScript`, `isScriptURL`, méthodes de longueur 1 ;
  `emptyHTML`, `emptyScript`, `defaultPolicy`, accesseurs `get` seul ;
  `getAttributeType`, `getPropertyType`, `getTypeMapping`),
  `TrustedTypePolicy` (`name` ; `createHTML`, `createScript`,
  `createScriptURL`, de longueur 1), et `TrustedHTML`, `TrustedScript`,
  `TrustedScriptURL` (`toString` et `toJSON`, de longueur 0).
- `trustedTypes` est un seul objet, le même par `window`, `self` et
  `globalThis`, sans propriété propre, en lecture seule (en mode strict,
  `Cannot set property trustedTypes of #<Window> which has only a getter`).
- `createPolicy(nom, options)` convertit le nom (`DOMString` : `5` donne
  `"5"`, `null` `"null"`, un symbole lève `Failed to execute 'createPolicy'
  on 'TrustedTypePolicyFactory': Cannot convert a Symbol value to a
  string`), puis lit dans les options, si elles ne sont ni `undefined` ni
  `null`, `createHTML`, `createScript` et `createScriptURL`, dans cet ordre,
  chacun `undefined` ou une fonction (`null` compris, le reste lève `Failed
  to read the 'createHTML' property from 'TrustedTypePolicyOptions': The
  given value is not a function.`) ; des options qui ne sont pas un objet
  lèvent `The provided value is not of type 'TrustedTypePolicyOptions'.`
  Tout nom est permis, le même plusieurs fois (deux politiques distinctes),
  sauf `default` une seconde fois : `Policy with name "default" already
  exists.` ; la politique `default` est alors `defaultPolicy`, `null`
  avant.
- `createHTML(entrée, ...autres)` convertit l'entrée en chaîne, puis
  appelle la fonction des options avec elle et les autres arguments tels
  quels, `this` indéfini (la fenêtre pour une fonction hors du mode
  strict) ; sans fonction : `Policy p's TrustedTypePolicyOptions did not
  specify a 'createHTML' member.` Ce qu'elle rend devient une chaîne
  (`null` et `undefined` la chaîne vide), dans un `TrustedHTML` neuf ; un
  symbole lève `Failed to execute 'invoke' on 'CreateHTMLCallback': Failed
  to execute 'createHTML' on 'TrustedTypePolicy': Cannot convert a Symbol
  value to a string`, et ce que la conversion lève d'autre voit son message
  préfixé de `Failed to execute 'invoke' on 'CreateHTMLCallback': `.
- Une valeur sûre n'a pas de propriété propre ; `toString`, `toJSON`,
  `String`, les gabarits, `JSON.stringify` donnent sa chaîne ; `isHTML`
  n'est vrai que pour un vrai `TrustedHTML` (ni chaîne, ni
  `Object.create(TrustedHTML.prototype)`). `emptyHTML` et `emptyScript`
  sont chacun un seul objet, de chaîne vide.
- Les puits prennent les chaînes et les valeurs sûres : `innerHTML` et
  `setAttribute` prennent la chaîne propre d'une valeur du bon type, même
  si son `toString` a été remplacé ; `innerHTML` convertit un
  `TrustedScript` comme tout objet (par son `toString`), `setAttribute`
  prend la chaîne propre des trois types ; `textContent` convertit toujours
  par `toString`. La politique `default` n'est pas consultée.
- Un `<meta http-equiv="Content-Security-Policy">` du corps n'est pas
  appliqué : seuls ceux de la tête le sont.

**YouTube exige les valeurs sûres.** Sa réponse porte
`Content-Security-Policy: require-trusted-types-for 'script'`. Sous une
telle politique, Chromium refuse une chaîne dans un puits : il la passe à
la politique `default` s'il y en a une, sinon lève un `TypeError` et
signale une violation (événement `securitypolicyviolation`, message de la
console). Les puits sont ceux de `trustedTypes.getTypeMapping()` :
`innerHTML` et `outerHTML` de tout élément (`TrustedHTML`), 363 attributs
de gestionnaires d'événements connus (`TrustedScript`), `src` et
`href` de `script`, `src` d'`embed`, `data` et `codebase` d'`object`
(`TrustedScriptURL`), `srcdoc` d'`iframe` (`TrustedHTML`), et `text`,
`textContent`, `innerText`, `src` de `HTMLScriptElement`. Relevé dans des
cadres dont la tête porte la politique : les politiques se font comme sans
elle, et les puits prennent les valeurs du type qu'ils veulent (et les
chaînes ailleurs : `title`, `data-x`, `textContent` d'un `div`).

**Ce que Nav fournit.** Les cinq interfaces et `trustedTypes` sur la
fenêtre, avec les conversions, les messages et l'ordre relevés. Les
valeurs sont des objets transitoires de l'hôte (M6s), oubliés quand les
scripts les lâchent ; `emptyHTML` et `emptyScript` sont gardés pour la vie
de la page. Les politiques sont gardées pour la vie de la page, avec les
fonctions de leurs options (leur enveloppe l'est comme celle d'un nœud).
`innerHTML` prend la chaîne propre d'un `TrustedHTML`, `setAttribute` celle
des trois types ; les autres membres convertissent par `toString`, comme
Chromium.

Pour savoir si une politique exige les valeurs sûres, la page reçoit sa
réponse : `nav-net` garde les valeurs des en-têtes
`Content-Security-Policy` et `Content-Security-Policy-Report-Only`
(`Resource::security_policies`), `nav-engine` les porte dans la `Source`
(`Source::with_security_policies`, par `PageLoader::load`) et les donne à
la page avant les scripts, par `Page::set_response(Response)` de
`nav-dom-js`. La page y lit, et dans les `<meta http-equiv>` enfants de sa
tête (relus à chaque puits, gardés une fois vus, comme Chromium applique
une politique insérée), deux faits : une directive
`require-trusted-types-for`, et une directive `trusted-types`. Nav
n'applique aucune politique : ce qu'elles changeraient est refusé. Une
`Page` sans réponse (les tests, un fichier) n'en a aucune.

**Refusé.** `getAttributeType`, `getPropertyType`, `getTypeMapping` (des
tables de puits que Nav n'a pas) ; une exception levée en convertissant ce
que rend la fonction d'une politique (Chromium en réécrit le message, sans
qu'on sache si c'est le même objet). Sous `require-trusted-types-for`, d'un
en-tête (même `Report-Only`, où Chromium consulte la politique `default`
et signale) ou de la tête : `innerHTML` donné autre chose qu'un
`TrustedHTML` (`null` compris), `setAttribute` d'un attribut de puits
donné autre chose que sa valeur sûre — tout nom commençant par `on`, un
peu plus que Chromium, qui laisse passer une chaîne dans `onx`. Sous une
directive `trusted-types`, qui restreint les noms : `createPolicy`.

**Écarts gardés.** `trustedTypes` est sur `Window.prototype` (Chromium
l'a propre à la fenêtre, comme `navigator`, M6ah). Une politique est
gardée pour la vie de la page même quand plus rien ne la tient. Un
`<meta>` dont le `content` change après son insertion est lu tel qu'il est
au prochain puits (Chromium garde la politique de l'insertion). Nav
n'applique pas le reste des politiques : en particulier, YouTube autorise
ses scripts par `script-src 'nonce-…' 'strict-dynamic'`, que Nav ne
vérifie pas (écart antérieur, non traité ici).

Vérification : 17 cas calculés par Chromium dans
`tests/data/trusted-types.tsv` (`tests/data/gen-trusted-types.js` : les
interfaces et la liste triée des noms propres de leurs prototypes,
l'objet `trustedTypes`, les descripteurs, les écritures, `createPolicy` et
ses options, la politique `default`, les fonctions appelées et ce qu'elles
rendent, les valeurs, `isHTML` et ses sœurs, `emptyHTML`, les receveurs,
les puits avec et sans `toString` remplacé, la politique `default` non
consultée, une politique dans le corps) et 4 dans
`tests/data/trusted-types-required.tsv`
(`tests/data/gen-trusted-types-required.js`, la politique dans la tête,
donnée à la page de Nav par sa réponse) ; 21 refus ; 5 000 valeurs faites
sans que les objets s'accumulent, dans les deux interprètes. `nav-net` :
les deux en-têtes sont gardés, dans l'ordre. `nav-engine` : une page servie
avec une politique qui exige les valeurs sûres refuse une chaîne dans
`innerHTML`, une page sans elle la prend.

### M6ak — `CustomEvent` (étape 6, reprise pour YouTube)

Un script de YouTube s'arrêtait sur le global `CustomEvent`. Relevé dans
Chromium 156, sur une page vide servie en HTTP, chaque cas dans un cadre
`srcdoc`.

**Ce que fait Chromium.**

- `CustomEvent` hérite d'`Event` (son objet d'`Event`, son prototype
  d'`Event.prototype`), de `length` 1 ; l'appeler lève `Please use the
  'new' operator…`. Son prototype a deux membres : `detail`, accesseur
  `get` seul, et `initCustomEvent`, méthode de longueur 1. Un événement
  fait a pour seule propriété propre `isTrusted`, et se dit `[object
  CustomEvent]`.
- `new CustomEvent(type, init)` convertit le type (un symbole lève `Failed
  to construct 'CustomEvent': Cannot convert a Symbol value to a string`,
  rien lève `1 argument required, but only 0 present.`), puis lit
  `bubbles`, `cancelable`, `composed`, puis `detail`, dans cet ordre ;
  `detail` vaut `null` quand il manque ou vaut `undefined`, sinon la valeur
  même (le même objet, un symbole compris). `init` `undefined` ou `null`
  donne les valeurs par défaut, une fonction ou un tableau se lisent comme
  un objet, un nombre, une chaîne, un booléen ou un symbole lèvent `The
  provided value is not of type 'CustomEventInit'.`
- `initCustomEvent(type, bubbles, cancelable, detail)` est `initEvent` qui
  pose aussi `detail` (`null` sans quatrième argument) ; pendant la
  distribution, il ne change rien, `detail` compris. `initEvent` laisse
  `detail` tel quel.
- `document.createEvent('CustomEvent')` (casse indifférente) fait un
  `CustomEvent` sans type, de `detail` `null`.
- La distribution est celle des autres événements faits par un script :
  `isTrusted` faux, chemin et phases, `preventDefault`, le `detail` vu par
  tous les écouteurs ; écrire `detail` est ignoré hors du mode strict et
  lève en mode strict `Cannot set property detail of #<CustomEvent> which
  has only a getter`.

**Ce que Nav fournit.** La classe `CustomEvent`, transitoire comme les
autres événements (M6u), son constructeur, `detail`, `initCustomEvent`, et
`createEvent('CustomEvent')`. `detail`, une valeur du script, est tenu par
l'enveloppe de l'événement : `nav-js` ajoute à `HostContext`
`hold(enveloppe, valeur)`, `held(enveloppe)` et `receiver()` (l'enveloppe
sur laquelle un membre est appelé). La valeur vit dans un emplacement
interne de l'enveloppe, que le tas voit : un `detail` qui tient l'événement
forme un cycle que la passe des cycles libère, là où une poignée gardée
vivrait autant que le royaume.

**Refusé.** Ce que `dispatchEvent` refusait déjà, pour ces événements aussi
(un événement non initialisé ou en cours de distribution lève une
`DOMException`), et construire une sous-classe (M6af).

Vérification : 11 cas calculés par Chromium dans
`tests/data/custom-event.tsv` (`tests/data/gen-custom-event.js` :
l'interface et la liste triée des noms propres de son prototype, les
descripteurs, l'objet fait, le constructeur et 23 listes d'arguments,
l'ordre de lecture du dictionnaire et ses erreurs, `initCustomEvent` et
`createEvent`, les receveurs, l'écriture de `detail`, la distribution avec
un `detail` partagé, `initCustomEvent` pendant la distribution, un
événement de `createEvent` distribué deux fois, un `click` fait par un
script) ; 3 refus ; 3 000 événements dont le `detail` tient l'événement,
libérés, dans les deux interprètes.

### M6al — `navigator.userAgentData` (étape 6, reprise pour YouTube)

Un script de YouTube s'arrêtait sur `userAgentData` de `Navigator` (un
script de la page cherche `Firefox` dans `brands` ; le module de base lit
`brands`, puis demande `getHighEntropyValues(['platform',
'platformVersion', 'architecture', 'model', 'uaFullVersion'])`). Relevé
dans Chromium 156, sur une page vide servie en HTTP depuis `localhost`
(un contexte sûr), chaque cas dans un cadre `srcdoc`, et sur
`http://example.com/` pour un contexte qui ne l'est pas.

**Ce que fait Chromium.**

- `userAgentData` n'existe que dans un contexte sûr : sur
  `http://example.com/`, `isSecureContext` est faux, `'userAgentData' in
  navigator` et `in Navigator.prototype` sont faux, alors que l'interface
  `NavigatorUAData` existe.
- Dans un contexte sûr, c'est un accesseur de `Navigator.prototype` qui
  rend **un objet neuf à chaque lecture** (`u === navigator.userAgentData`
  est faux), `[object NavigatorUAData]`, sans propriété propre ; son
  interface, sans parent, ne s'appelle ni ne se construit. Son prototype a
  `brands`, `mobile`, `platform` (accesseurs `get` seul), et
  `getHighEntropyValues` (longueur 1) et `toJSON` (longueur 0).
- `brands` rend **un tableau gelé neuf** à chaque lecture, d'objets
  ordinaires `{brand, version}` qui ne le sont pas (les modifier tient) ;
  chez Chromium : `Not:A-Brand` 8 (une marque inventée, pour que les sites
  ne s'y fient pas) et `Chromium` 156. `mobile` est faux, `platform`
  `"Windows"`.
- `toJSON()` rend un objet neuf `{brands, mobile, platform}`, ni lui ni
  ses tableaux n'étant gelés ; `JSON.stringify(navigatorUAData)` passe par
  lui.
- `getHighEntropyValues(hints)` rend une promesse. `hints` est une
  `sequence<DOMString>` : rien lève `1 argument required, but only 0
  present.`, une valeur qui n'est pas un objet `The provided value cannot
  be converted to a sequence.`, un objet sans itérateur `The object must
  have a callable @@iterator property.`, un symbole `Cannot convert a
  Symbol value to a string`, tous préfixés de `Failed to execute
  'getHighEntropyValues' on 'NavigatorUAData': ` et rendus comme une
  promesse rejetée, non levés ; de même `Illegal invocation` sur un autre
  receveur (où les accesseurs lèvent). La promesse tient un objet neuf qui
  a toujours `brands`, `mobile` et `platform`, plus les indices demandés
  parmi `architecture`, `bitness`, `formFactors`, `fullVersionList`,
  `model`, `platformVersion`, `uaFullVersion` et `wow64` (les autres noms
  sont ignorés), ses clés dans l'ordre alphabétique (un dictionnaire de Web
  IDL). Chromium la résout dans une tâche que l'appel met en file : avant
  un `setTimeout(…, 0)` posé après l'appel, après un posé avant, et après
  les tâches déjà dues quand l'appel vient d'une tâche.

**Ce que Nav fournit.** Dans un contexte sûr, l'interface
`NavigatorUAData` et `navigator.userAgentData`, un objet neuf par lecture
(une classe transitoire), avec ce que Nav est :

- `brands` : un tableau gelé neuf d'une seule marque, celle du navigateur,
  avec sa version significative (la version complète jusqu'au premier
  point) — `Nav` `0` aujourd'hui. Pas de marque inventée : rien ne la
  demande, et ce serait une valeur fausse. `toJSON()` et les résultats de
  `getHighEntropyValues` donnent la même liste, en tableaux ordinaires
  neufs.
- `mobile` : faux, Nav étant un navigateur de bureau sans interface mobile.
- `platform` : `"Windows"` sous Windows, refusé ailleurs, comme
  `navigator.platform` (M6ah) : les valeurs de Chromium hors de Windows ne
  sont pas relevées.
- Les indices que Nav peut dire honnêtement : `uaFullVersion` et
  `fullVersionList` (la version complète, `0.1.0`), `bitness` `"64"` et
  `wow64` faux pour une construction 64 bits sous Windows (un processus 64
  bits tourne sur un processeur 64 bits et n'est jamais un processus
  32 bits de WOW64), `model` vide sous Windows (Chromium n'y nomme aucun
  modèle). La promesse est résolue par une tâche mise en file par l'appel,
  à l'instant de l'appel, à son rang parmi les minuteries.

Le nom et la version viennent de l'embarqueur, `Brand { name, version }`
ajouté à `nav_dom_js::Navigator` ; `nav-engine` y met `BRAND` (`"Nav"`) et
`VERSION` (la version de `nav-net`), constantes de `nav-net` désormais
publiques, celles que l'en-tête `User-Agent` nomme (un test de `nav-net`
le vérifie). Le contexte sûr vient de l'URL du document, que la page reçoit
désormais avec sa réponse (`Response::url`, donnée par `nav-engine`) :
`https:` et `wss:`, et `http:` ou `ws:` sur la boucle locale (`localhost`
et ses sous-domaines, `127.0.0.0/8`, `[::1]`). Dans une page qui n'est pas
un contexte sûr, la page retire `userAgentData` de `Navigator.prototype`
avant ses scripts, comme si le membre n'y avait jamais été.
`window.isSecureContext` vient avec, de la même URL.

**Ce que `nav-js` gagne.** Ce que l'hôte ne savait pas faire, nécessaire
ici et pour la suite (M6am à M6ao), dans `host.rs`, `realm.rs` et
`heap.rs` (et la signature des tâches de l'hôte dans `exec.rs` et
`reference.rs`) :

- `HostContext::new_object`, `new_array`, `new_promise`, `resolve`,
  `reject`, `iterate` (les itérables du moteur, que les scripts ne peuvent
  pas encore étendre), `delete` ;
- `HostContext::queue_task` : une tâche de l'hôte, due à l'instant où elle
  est mise en file, rangée avec les minuteries par instant puis par ordre
  de création ; elle tourne hors de toute minuterie (celles qu'elle pose
  commencent un nouvel emboîtement). Des tâches qui se mettent en file
  l'une l'autre ne font pas avancer l'horloge (les minuteries le font, par
  le délai minimal des minuteries trop emboîtées) : `Realm::advance`
  s'arrête après 10 000 tâches à un même instant, sur une erreur de
  limite, le reste attendant l'appel suivant, plutôt que de ne jamais
  rendre la main à l'embarqueur ;
- `HostClass::promising` : les méthodes qui rendent une promesse rendent
  ce qu'elles lèveraient, contrôle du receveur compris, en promesse
  rejetée, le message d'`Illegal invocation` nommant alors la méthode et
  l'interface, comme Web IDL et Chromium ;
- les tableaux gelés (`HostContext::new_frozen_array`, les `FrozenArray` de
  Web IDL) : `nav-js` n'a pas d'objets gelés (`Object.freeze` y est
  refusé) ; un tableau marqué gelé se lit comme tout tableau, et **toute
  modification en est refusée** — méthodes qui le changent (`push`, `pop`,
  `shift`, `unshift`, `splice`, `reverse`, `fill`, `sort`), écriture d'un
  indice, de `length` ou d'une propriété nommée (chemin court de l'IR typé
  compris), `delete`, `Object.assign`, changement de prototype,
  `defineProperty`, et la lecture d'un descripteur, qui le dirait
  modifiable ; un tableau gelé dans la chaîne des prototypes refuse
  l'écriture qui le traverserait. Chromium ignorerait l'écriture hors du
  mode strict et lèverait en mode strict : Nav ne distingue pas ces cas et
  refuse.

**Refusé.** `userAgentData` sans URL de l'embarqueur, ou avec une URL dont
la réponse n'est pas relevée (`file:`, `about:`, `data:`), et
`isSecureContext` de même ; sans marque de l'embarqueur, `brands`,
`toJSON` et `getHighEntropyValues` ; `platform` hors de Windows. Les
indices sans valeur honnête : `platformVersion` (la version du système,
pour Windows celle de l'`UniversalApiContract`, demanderait une requête au
système que Nav ne fait pas), `formFactors` (Nav ne sait pas la forme de
l'appareil), `architecture` (une construction x86 peut tourner émulée sur
un processeur ARM, que Chromium nommerait ; la valeur de Chromium sur ARM
n'est pas relevée), et hors de Windows `bitness`, `wow64` et `model`. Un
indice refusé refuse l'appel entier. Toute modification d'un tableau gelé.

**Écarts gardés.** `userAgentData` est le seul membre réservé aux
contextes sûrs que la page retire : les autres membres de Chromium refusés
(`serviceWorker`, `clipboard`…) répondent encore vrai à `in` dans une page
qui n'est pas un contexte sûr. Le module de base de YouTube demande
`platformVersion` et `architecture` : l'appel, quand il viendra, sera
refusé.

Vérification : 12 cas calculés par Chromium dans `tests/data/ua-data.tsv`
(`tests/data/gen-ua-data.js` : l'interface et la liste triée des noms
propres de son prototype, l'objet et son identité, les descripteurs,
`brands` et ses entrées, `toJSON`, les clés de 7 listes d'indices, 13
arguments et leurs rejets, les receveurs, l'ordre de la résolution parmi
les minuteries, dans une tâche, les écritures en mode strict), dans une
page à `http://localhost:8765/`, la marque de Nav donnée (seule la forme y
est, et les valeurs que Nav partage avec Chromium par définition) ; les
valeurs données par l'embarqueur (autre marque, `0.1.0`, `Windows`) ; une
page à `http://example.com/` sans `userAgentData` ; 21 refus ; 100
promesses non résolues libérées avec la page, dans les deux interprètes.
`nav-js` : un tableau gelé se lit et refuse 20 modifications, en mode
strict ou non ; les tâches de l'hôte parmi les minuteries ; les méthodes
qui rendent une promesse ; l'itération et les valeurs tenues par les
enveloppes, sans fuite. `nav-net` : `USER_AGENT` nomme `BRAND`/`VERSION`.
`nav-engine` : une page servie sur la boucle locale est un contexte sûr et
lit la marque de `nav-net`, une page `about:blank` refuse
`isSecureContext`.

### M6am — `IntersectionObserver` et `IntersectionObserverEntry` (étape 6, reprise pour YouTube)

Un script de YouTube (le polyfill `intersection-observer.min.js`)
s'arrêtait sur le global `IntersectionObserverEntry` : il regarde si
`IntersectionObserver`, `IntersectionObserverEntry` et
`intersectionRatio` de son prototype existent, et ne fait rien d'autre
quand ils existent. Relevé dans Chromium 156, sur une page vide servie en
HTTP, chaque cas dans un cadre `srcdoc`.

**Ce que fait Chromium.**

- Deux interfaces sans parent. `IntersectionObserver`, de longueur 1, se
  construit (l'appeler lève `Please use the 'new' operator…`) ; son
  prototype a `root`, `rootMargin`, `scrollMargin`, `thresholds`, `delay`,
  `trackVisibility` (accesseurs `get` seul), `observe` et `unobserve`
  (longueur 1), `disconnect` et `takeRecords` (longueur 0).
  `IntersectionObserverEntry` ne se construit pas (`Illegal constructor`)
  ; son prototype a `time`, `rootBounds`, `boundingClientRect`,
  `intersectionRect`, `isIntersecting`, `isVisible`, `intersectionRatio` et
  `target`.
- Le constructeur vérifie d'abord sa fonction de rappel (rien : `1 argument
  required, but only 0 present.` ; autre chose qu'une fonction, une classe
  comprise étant une fonction : `parameter 1 is not of type 'Function'.`),
  puis lit les options dans l'ordre alphabétique (`delay`, `root`,
  `rootMargin`, `scrollMargin`, `threshold`, `trackVisibility`) : des
  options qui ne sont ni un objet, ni `undefined`, ni `null` lèvent `The
  provided value is not of type 'IntersectionObserverInit'.` ; un `root`
  qui n'est ni un élément (HTML, SVG…) ni le document lève `Failed to read
  the 'root' property from 'IntersectionObserverInit': The provided value is
  not of type '(Document or Element)'.` (la fenêtre, un texte, un objet) ;
  `delay` et chaque seuil passent par `ToNumber` et lèvent pour un symbole
  (`Cannot convert a Symbol value to a number`) ou une valeur infinie ou
  `NaN` (`The provided double value is non-finite.`), avec le même préfixe ;
  `threshold` est une liste si c'est un objet itérable, sinon un nombre (un
  objet non itérable donne `NaN`). Ensuite seulement, les marges sont
  analysées, puis les seuils vérifiés : hors de [0, 1], `RangeError:
  Failed to construct 'IntersectionObserver': Threshold values must be
  numbers between 0 and 1`.
- Les seuils sont gardés en simple précision (`0.2` devient
  `0.20000000298023224`), vérifiés après cet arrondi (`1.00000001` passe et
  vaut 1), triés, doublons gardés ; une liste vide vaut `[0]`.
- Une marge a de une à quatre longueurs séparées par des blancs, en pixels
  ou en pourcents, unités de casse quelconque ; elle se lit avec ses quatre
  côtés, comme en CSS. Les pixels sont **arrondis vers le bas** à l'entier
  (`1.5px` donne `1px`, `-1.5px` `-2px`, `-0px` `0px`), les pourcents
  gardent six chiffres significatifs (`12.345678%` donne `12.3457%`) ; un
  zéro en pourcents reste `0%` dans `rootMargin` et devient `0px` dans
  `scrollMargin`. Une marge invalide (`0` sans unité, `10em`, cinq
  longueurs) lève une `SyntaxError` (`DOMException`).
- `delay` est tronqué vers zéro (`99.9` donne 99, `-0.5` donne 0) ;
  `trackVisibility` vrai avec un `delay` sous 100 lève une `DOMException`
  (`NotSupportedError`).
- `root` rend l'élément ou le document donné, `null` sinon ; `thresholds`
  rend un tableau gelé neuf à chaque lecture ; `takeRecords()` un tableau
  vide neuf. `observe` et `unobserve` vérifient leur argument (rien : `1
  argument required…` ; autre chose qu'un élément, le document compris :
  `parameter 1 is not of type 'Element'.`).

**Ce que Nav fournit.** Les deux interfaces, et des observateurs
transitoires (oubliés quand les scripts les lâchent) faits avec ces
contrôles, ces conversions et ces messages, qui répondent ce que répond un
observateur qui n'observe rien : leurs attributs, `unobserve` d'un élément
(rien à cesser), `disconnect`, et `takeRecords` (aucune entrée). Les
marges sont lues par un analyseur à Nav, sur un sous-ensemble dont la
lecture de Chromium est sûre : des décimales simples (un signe, des
chiffres, un point, sans exposant) ; des pixels entiers sous 2^24, ou à au
plus deux décimales sous 65 536 (où l'arrondi vers le bas de Chromium, en
simple précision, et l'arrondi exact s'accordent) ; des pourcents à au
plus six chiffres significatifs, entre 0,0001 et un million (où ils
s'écrivent sans exposant), écrits par Nav sans passer par un nombre
flottant.

**Refusé.** `observe` d'un élément : livrer des entrées demande la mise en
page de la page, que les scripts n'ont pas encore (M6ae) ; un observateur
qui accepterait l'appel sans jamais rien livrer serait un écart
silencieux. Les marges hors du sous-ensemble lu, et celles qui lèvent une
`DOMException` ; `trackVisibility` avec un `delay` sous 100 ; un `delay`
au-delà de 2^53 ; un symbole en marge. Les membres des entrées (aucune
n'est jamais faite).

Vérification : 12 cas calculés par Chromium dans
`tests/data/intersection-observer.tsv`
(`tests/data/gen-intersection-observer.js` : les deux interfaces et la
liste triée des noms propres de leurs prototypes, la détection de
fonctionnalités, les descripteurs, 16 fonctions de rappel et options, 13
racines, 31 marges en `rootMargin` et en `scrollMargin`, 38 seuils, 19
délais et `trackVisibility`, l'ordre de lecture des options et de leurs
erreurs, un observateur et ses méthodes, les receveurs, les écritures en
mode strict) ; 36 refus ; 3 000 observateurs libérés ; les marges
refusées et acceptées par l'analyseur, dans les deux interprètes.

### M6an — `Blob` de texte (étape 6, reprise pour YouTube)

Un script de YouTube s'arrêtait sur le global `Blob` (il fait `new
Blob([new Uint8Array(bytes)])`). Relevé dans Chromium 156 sous Windows, sur
une page vide servie en HTTP, chaque cas dans un cadre `srcdoc`.

**Ce que fait Chromium.**

- `Blob`, sans parent, de longueur 0, se construit ; son prototype a `size`
  et `type` (accesseurs `get` seul), `slice`, `text`, `arrayBuffer`,
  `bytes`, `stream` et `textStream`, méthodes de longueur 0. Un blob n'a
  pas de propriété propre ; chaque `new Blob` en fait un autre.
- Les parties sont une `sequence` : `undefined` n'en donne aucune ; `null`,
  un nombre, une chaîne, un booléen ou un symbole lèvent `Failed to
  construct 'Blob': The provided value cannot be converted to a sequence.`,
  un objet sans itérateur (un pseudo-tableau compris) `The object must have
  a callable @@iterator property.` Chaque partie est un blob (ses octets),
  un tampon ou une vue typée, ou sinon une chaîne (`ToString` : `1`,
  `null`, `undefined`, `true`, `[object Object]`, `1,2`, `0` pour `-0`,
  `1e+21`, `[object HTMLParagraphElement]`…, un symbole levant `Cannot
  convert a Symbol value to a string`), écrite en UTF-8.
- Les options se lisent après les parties, dans l'ordre `endings` puis
  `type` : `endings` vaut `"transparent"` ou `"native"`, toute autre valeur
  (`'bad'`, `'NATIVE'`, `null`) levant `Failed to read the 'endings'
  property from 'BlobPropertyBag': The provided value 'bad' is not a valid
  enum value of type EndingType.` ; `type` passe par `ToString`, puis
  devient vide s'il contient un caractère hors de U+0020 à U+007E (`é`,
  une tabulation, U+007F), et sinon passe en minuscules ASCII. Des options
  qui ne sont pas un objet lèvent `The provided value is not of type
  'BlobPropertyBag'.` Avec `"native"`, sous Windows, `\r\n`, `\r` et `\n`
  des parties chaînes deviennent `\r\n` ; les parties blobs gardent leurs
  octets.
- `size` est le nombre d'octets, `type` le type gardé.
- `slice(start, end, contentType)` : `start` et `end` sont des `[Clamp]
  long long` (arrondis au plus proche, les moitiés vers le pair : `1.5` et
  `2.5` donnent 2 ; `NaN` donne 0), comptés depuis la fin quand ils sont
  négatifs, bornés à la taille ; le blob fait a pour type `contentType`
  traité comme `type`, et **le type vide** sans lui (pas celui du blob
  tranché).
- `text()` rend une promesse (ce qu'elle lèverait devient un rejet,
  `Illegal invocation` compris, nommant `text` et `Blob`) du texte décodé
  en UTF-8 : une marque d'ordre d'octets en tête ôtée (une seule), chaque
  suite invalide maximale remplacée par U+FFFD (une tranche qui coupe un
  caractère en donne).
- La promesse se règle après le script et ses microtâches ; Chromium lit
  le blob dans un autre processus, si bien qu'elle vient après les tâches
  déjà en file et celles que la tâche courante pose sans délai
  (`setTimeout(f, 0)`, `postMessage`), et, pour un blob d'un mégaoctet,
  après une minuterie d'une milliseconde : l'instant dépend du temps réel
  que prend la lecture.

**Ce que Nav fournit.** `Blob` de chaînes et de blobs, ses options, `size`,
`type`, `slice` et `text()`, avec ces conversions et ces messages ; les
blobs sont des objets transitoires de l'hôte, les tranches partagent les
octets du blob tranché. Le décodage est celui du standard Encoding (celui
de `String::from_utf8_lossy`, par sous-parties maximales). La promesse de
`text()` est réglée par une tâche que `nav-js` met en file **quand la
tâche courante se termine** (`HostContext::queue_task_later`, nouveau) :
après les tâches que le script ou la tâche ont posées, à l'instant de la
fin de la tâche, la lecture ne prenant aucun temps sur l'horloge virtuelle
de Nav (M6r). C'est l'ordre que Chromium donne pour un petit blob ; pour
un gros, une minuterie de quelques millisecondes peut passer avant chez
lui et non chez Nav, l'ordre de Chromium dépendant alors du temps réel.

**Refusé.** Les parties qui sont des tampons ou des vues typées :
`ArrayBuffer`, `Uint8Array` et leurs sœurs sont des globaux refusés de
`nav-js`, si bien qu'aucune ne peut arriver (`new Blob([new
Uint8Array(…)])` s'arrête sur `Uint8Array`) ; `arrayBuffer()` et `bytes()`
(des tampons) ; `stream()` et `textStream()` (des flux) ; un symbole en
`endings`, en position ou en type de `slice` (messages non relevés) ;
`endings: 'native'` hors de Windows (la fin de ligne de Chromium n'y est
pas relevée).

Vérification : 12 cas calculés par Chromium dans `tests/data/blob.tsv`
(`tests/data/gen-blob.js` : l'interface et la liste triée des noms propres
de son prototype, les descripteurs, 20 listes de parties, les textes
qu'elles donnent, 23 options, les fins de ligne, l'ordre de lecture et ses
erreurs, 24 tranches et 12 textes de tranches, la promesse après le script
et ses microtâches, les receveurs et les rejets, les écritures en mode
strict) ; l'ordre de la promesse parmi les minuteries, dans un script et
dans une minuterie ; 9 refus ; 3 000 blobs libérés ; les conversions, sous
Windows, dans les deux interprètes. `nav-js` : une tâche mise en file pour
la fin de la tâche courante passe après les tâches que celle-ci pose.

### M6ao — `window.postMessage` vers la même fenêtre (étape 6, reprise pour YouTube)

Deux scripts de YouTube s'arrêtaient sur `postMessage` de `Window` : SPF
(`spf.js`) vérifie que `postMessage("", "*")` est asynchrone, puis
s'envoie `"spf:" + n` pour remettre du travail à plus tard, plus vite
qu'avec `setTimeout`. Relevé dans Chromium 156, sur une page vide servie
en HTTP depuis `http://localhost:8765`, chaque cas dans un cadre `srcdoc`
(qui a l'origine de la page qui le contient).

**Ce que fait Chromium.**

- `postMessage(message, targetOrigin, transfer)` ou `postMessage(message,
  options)` (de longueur 1 ; sans argument, `1 argument required, but only
  0 present.`). Un second argument objet (fonction, tableau compris),
  `undefined` ou `null` est le dictionnaire d'options, lu dans l'ordre
  `transfer` (hérité de `StructuredSerializeOptions`), puis
  `includeUserActivation`, puis `targetOrigin` (`"/"` par défaut, et pour
  un appel à un argument) ; sinon c'est `targetOrigin`, converti en chaîne
  (un symbole lève `Cannot convert a Symbol value to a string`), et le
  troisième argument `transfer`. `transfer` est une `sequence<object>` :
  `5` ou `'ab'` lèvent `The provided value cannot be converted to a
  sequence.`, `{}` `The object must have a callable @@iterator property.`,
  `[5]` ou `[null]` `Failed to convert value to 'object'.` (préfixe `Failed
  to execute 'postMessage' on 'Window': `, et pour les options `Failed to
  read the 'transfer' property from 'StructuredSerializeOptions': `).
- La cible : `*`, `/` (l'origine de la page), ou une URL dont l'origine
  est comparée à celle de la page (`HTTP://LOCALHOST:8765`,
  `http://localhost:8765/a/b?c#d` conviennent) ; une autre origine (autre
  hôte, schéma, port, `127.0.0.1` pour `localhost`) fait **abandonner le
  message sans erreur** ; ce qui n'est pas une URL (`bad`, `5`, `''`,
  `http://localhost:8765:80`, `data:…`) lève une `SyntaxError`
  (`DOMException`).
- Le message est copié par le clonage structuré au moment de l'appel ; une
  fonction, un symbole, un nœud lèvent une `DataCloneError`.
- La livraison est une tâche mise en file par l'appel, à son rang parmi
  les minuteries (un `setTimeout(f, 0)` posé avant passe avant, un posé
  après passe après), un message par tâche, y compris pour un message
  envoyé depuis un écouteur ou une minuterie.
- L'événement est un `MessageEvent` sûr (`isTrusted` vrai), `message`, ni
  remontant ni annulable, envoyé à la fenêtre (`eventPhase` 2, le document
  n'est pas sur le chemin) : `data` la copie, `origin` l'origine de
  l'émetteur (`http://localhost:8765`), `lastEventId` vide, `source` la
  fenêtre, `ports` un tableau gelé vide (le même à chaque lecture),
  `userActivation` `null`. Le gestionnaire `onmessage` prend son rang parmi
  les écouteurs ; les microtâches passent entre deux écouteurs ; une
  exception est signalée et l'écouteur suivant s'exécute.
- **À la fenêtre, sa cible, Chromium appelle les écouteurs dans l'ordre où
  ils ont été ajoutés, de capture ou non**, en une seule passe, alors qu'à
  un nœud cible il appelle ceux de capture d'abord ; relevé aussi pour un
  `Event` envoyé par un script à la fenêtre.

**Ce que Nav fournit.** `postMessage` sur la fenêtre, avec ces surcharges,
ces conversions, ces messages et cet ordre de lecture ; l'interface
`MessageEvent` et ses membres ; la livraison par une tâche de `nav-js`
(`HostContext::queue_task`, M6al) à l'instant de l'appel, hors de toute
minuterie (les minuteries posées par un écouteur commencent un nouvel
emboîtement, sans le délai minimal de 4 ms des minuteries trop
emboîtées). La page connaît son origine par l'URL que l'embarqueur lui
donne (`Response::url`, M6al), analysée, comme les cibles, par la crate
`url` (celle de `nav-net`, désormais aussi dépendance de `nav-dom-js`).
L'enveloppe de l'événement tient sa donnée, son origine et ses `ports`
(M6ak).

**Ce qui change ailleurs.** Un événement dont la cible est la fenêtre
appelle désormais ses écouteurs en une seule passe, dans l'ordre d'ajout,
comme Chromium : `load` et `resize` (que l'embarqueur envoie) et les
événements envoyés à la fenêtre par un script appelaient jusqu'ici ceux de
capture d'abord, un écart que les tables n'avaient pas relevé.

**Refusé.** Le clonage structuré des objets (tableaux, objets ordinaires,
dates, cartes… : leurs accesseurs seraient appelés, leur ordre de clés
copié), et ce qui lèverait une `DataCloneError` (fonctions, symboles,
nœuds, blobs compris : Chromium les copie, Nav ne le fait pas encore) ;
seules les valeurs primitives (`undefined`, `null`, booléens, nombres,
`-0` et `NaN` compris, chaînes) sont envoyées. Les cibles qui lèvent une
`SyntaxError`, celles dont l'origine est opaque (`file://`), celles qui ne
sont pas en ASCII (dont l'analyse n'est pas comparée à celle de Chromium).
Un `transfer` non vide (ports, tampons) et, dans les options, un `transfer`
qui contient autre chose qu'un objet (message non relevé) ;
`includeUserActivation` vrai (Nav n'a pas d'activation par l'utilisateur) ;
`postMessage` sans URL de l'embarqueur ou avec une origine opaque (un
fichier ouvert par `nav-cli`) ; le constructeur de `MessageEvent`,
`document.createEvent('MessageEvent')` et `initMessageEvent`. Une page
dont les messages s'envoient l'un l'autre sans fin, à un même instant :
Chromium la fait tourner indéfiniment entre deux images, Nav s'arrête
après 10 000 tâches à cet instant sur une erreur de limite (M6al), pour
rendre la main à l'embarqueur.

Vérification : 12 cas calculés par Chromium dans
`tests/data/post-message.tsv` (`tests/data/gen-post-message.js` :
l'interface et la liste triée des noms propres de son prototype, les
descripteurs, l'événement livré, 13 valeurs, 21 cibles et options, 9
erreurs et l'ordre de lecture des options, l'ordre des messages parmi les
minuteries et les microtâches, un message envoyé depuis un écouteur, une
exception d'écouteur, l'ordre des écouteurs à la fenêtre,
`stopImmediatePropagation`, l'événement après sa livraison, les receveurs
et les écritures en mode strict), dans une page à
`http://localhost:8765/oracle/blank.html` ; 21 refus, et un refus dans la
tâche d'un message ; 3 000 messages envoyés de proche en proche, des
messages abandonnés et un message encore en file libérés avec la page,
dans les deux interprètes.

### M6ap — mesure sur un corpus de sites

Depuis M6w, le travail suivait les scripts de YouTube, un site à la fois.
Pour choisir le suivant sur des chiffres, `nav-corpus` (un binaire de
`nav-cli`, avec la fonctionnalité `scripts`) charge les pages d'accueil
d'une liste fixe de 110 sites (`corpus/sites.txt` : 72 mondiaux, 38
français) et dit ce qu'il advient de chaque script. `corpus/README.md`
donne la commande et le détail de la méthode ; le résumé daté de chaque
relevé va dans `corpus/results/`.

**Ce que le moteur garde.** `Page::script_records` donne, pour chaque
élément `<script>` HTML dans l'ordre de l'arbre (blocs de données et
scripts sautés compris), son `src`, sa taille et son issue : exécuté
jusqu'au bout, en échec avec l'erreur de `nav-js` (`Unsupported`,
`Uncaught`, `Syntax`, `Limit`, `Internal`), ou non exécuté et pourquoi ;
puis `DOMContentLoaded`, `load`, les minuteries et les étapes de mise en
place qui ont échoué, et les exceptions que les écouteurs et les
minuteries ont levées et que le moteur a signalées. Un `ScriptObserver`
donné à `PageLoader::with_script_observer` entend les mêmes
enregistrements pendant l'exécution, le début de chaque tâche d'abord :
un chargement qui ne finit pas nomme encore le script qui tournait.
`Source` garde le statut de la réponse du document. `nav --script-report
<fichier>` écrit ces enregistrements, une ligne à tabulations chacun
(format en tête de `crates/nav-cli/src/report.rs`), puis l'URL finale, le
statut, la taille et le titre de la page ; la sortie habituelle de `nav`
ne change pas, et l'option est refusée sans la fonctionnalité `scripts`.

**La méthode.** Un processus `nav` par site, six à la fois par défaut,
chacun arrêté après 150 s : une boucle sans fin, une panique ou un
débordement de pile ne touchent que leur site. Aucun nouvel essai, aucun
cookie gardé, aucune connexion, aucun formulaire. `nav-corpus` additionne
ensuite les rapports : totaux en nombre et en octets, causes de refus
classées par les sites qu'elles bloquent, exceptions non rattrapées (et
pour chacune, si elle est le premier échec de sa page : les autres peuvent
n'être que la suite d'un refus), ce qui n'a pas été exécuté, et les sites
qui n'ont peut-être pas servi leur vraie page. Les messages de Nav gardent
leur cause entre accents graves, les URL deviennent `[url]`, les noms et
les chaînes des exceptions `…`. `nav-corpus summarize` réécrit le résumé
depuis les rapports, sans rien recharger.

**Ce qui est un script.** Chaque élément `<script>` HTML du document tel
que servi. Comptés : les scripts classiques, en ligne ou par `src`, et
les modules, que Chrome exécute (Nav ne les exécute pas encore : ils
comptent comme non exécutés). Hors compte : les scripts `nomodule` et les
blocs de données (`application/ld+json`, `importmap`,
`speculationrules`…), que Chrome n'exécute pas non plus. Un `src` qui
répond par une erreur HTTP compte, mais ne bloque rien : Chrome ne
l'exécute pas davantage.

**Vraies pages.** Un site qui répond par un mur exécute les scripts du
mur, pas les siens. Au relevé du 15 décembre, 23 sites répondent 401 ou
403, la plupart par une page de défi de quelques centaines d'octets ou un
« Just a moment... », et les causes de leurs scripts montaient dans le
classement sans bloquer de vraies pages : `referrer` de `Document`
bloquait 13 sites, dont deux vraies pages ; `nonce` d'`HTMLElement` 5,
dont aucune. Le résumé compte donc d'abord sur les vraies pages : rapport
complet, statut 2xx, titre sans indice de défi, de consentement ou
d'erreur (les mots de `summary.rs`), HTML d'au moins 2 Ko. Une redirection
vers un autre hôte n'exclut pas : `zoom.us` vers `zoom.com`, `notion.so`
vers `notion.com`, `yahoo.com` vers `fr.yahoo.com` servent la page du
site. Un site arrêté au temps limite ou par un arrêt de `nav` n'a pas de
page connue : il ne compte qu'avec tous les sites, dont les tableaux
suivent. Pour chaque vraie page, le résumé donne aussi le premier échec,
dans l'ordre d'exécution, qui arrête ce que Chrome exécuterait ; regroupés
par cause, ils disent ce qui débloque le plus de pages au pas suivant.
L'heuristique garde quelques murs servis en 2xx sous un titre ordinaire :
`booking.com` (202, sans titre), `amazon.com` et `aliexpress.com` (2 Ko,
sans titre), `canva.com` (« Unsupported client ») ; la colonne « Vraie
page » du détail par site les montre.

**Limites.**

- Nav envoie son propre User-Agent (`Mozilla/5.0 (compatible; Nav/…)`) :
  les serveurs lui servent d'autres pages qu'à Chrome, et les murs
  anti-robots, les pages d'erreur et les pages minuscules en écartent
  environ un quart (27 sites sur 110 hors des vraies pages le
  15 décembre).
- La page d'accueil seule, sans cookie, depuis une adresse française : ni
  les pages intérieures, ni les sessions connectées.
- Aucune interaction : seules les minuteries dues à 0 ms s'exécutent ; les
  suivantes, les réponses du réseau (`fetch`, `XMLHttpRequest`) et les
  événements de l'utilisateur ne sont pas mesurés.
- Seuls les scripts du HTML servi sont comptés : ceux qu'un script ajoute
  ne sont ni exécutés ni comptés, alors que Chrome les exécuterait.
- Tous les scripts s'exécutent après l'analyse, dans l'ordre du document
  (M6v) : une exception peut venir de cet ordre plutôt que du moteur.
- « Exécuté jusqu'au bout » ne veut pas dire « comme dans Chrome » : le
  relevé ne compare pas les résultats.
- Les sites changent chaque jour : deux relevés se comparent mieux par
  causes que site à site.

**Premiers chiffres** (15 décembre 2026, js-compiler-0.2, commit
`990dfb2`, 3 chargements à la fois, 77 s ;
`corpus/results/2026-12-15.md`). 109 sites mesurés, aucun temps limite,
aucun arrêt de `nav` ; `boulanger.com` n'a pas répondu à temps. 83 vraies
pages (75,5 %). Sur elles, 2 497 scripts comptés : 49,8 % exécutés
jusqu'au bout (19,0 % des octets), 39,3 % refusés (73,1 % des octets),
4,4 % arrêtés par une exception non rattrapée, 4,8 % de modules non
exécutés, 15 erreurs de syntaxe sur 10 sites (5,4 % des octets). Une
seule vraie page va au bout de tous ses scripts, `reddit.com` (un script,
et son `DOMContentLoaded` est refusé). Causes de refus en tête, par sites
bloqués : trous dans les littéraux de tableau (27), fonctions déclarées
dans un bloc (22), `document.cookie` (19), tête de `for` qui lit sa
propre variable (18), fonctions génératrices (18), `currentScript` (17
sites, mais 253 scripts, la première par scripts). Premier blocage :
`currentScript` sur 8 pages, `document.cookie` et les fonctions dans un
bloc sur 5, les modules et `localStorage` sur 4. Aucune exception non
rattrapée n'est le premier échec de sa page : toutes suivent un refus.

**Trois bogues de l'analyseur.** Sous l'exactitude stricte, une erreur de
syntaxe que Chrome ne lève pas est un bogue de Nav. Les 15 erreurs du
relevé en montrent trois, reproduits sur des pages locales et comparés à
Node.js. Aucune n'est le premier échec de sa page, mais chacune arrêtera
son script quand les refus d'avant seront levés.

- `in` dans la tête d'un `for` : l'interdiction de `in` dans
  l'initialisation d'un `for` classique (sans elle, `for (x = a in b; …)`
  se lirait comme un `for…in`) n'est pas levée là où la grammaire la
  lève : entre parenthèses, dans un littéral de tableau ou d'objet, dans
  le corps d'une fonction, d'une fonction fléchée à accolades ou d'une
  classe. `for (var i = ("a" in o) ? 1 : 0; …)` donne « expected `)`,
  found `in` », `for (var f = function () { return "a" in o; }; …)`
  « expected `;`, found `in` ». C'est 12 des 15 erreurs, sur 9 sites
  (Instagram, Apple, Bloomberg, Slack, Vimeo, Imgur, OpenAI, l'OMS,
  Dailymotion), dont un script de 4,4 Mo d'Instagram et un de 2 Mo
  d'Imgur. La forme de l'annexe B `for (var x = 0 in o)`, acceptée hors du
  mode strict, est refusée aussi (« Invalid left-hand side in
  for-loop »).
- Redéclarations légales rejetées : `function M(){} var M;`,
  `var M; function M(){}`, deux `function M` dans un même corps, un
  paramètre et une fonction de même nom, `for (var M in …)` puis
  `function M(){}` donnent « `M` is already declared » ;
  `try {} catch (M) { var M; }` (annexe B) est rejeté par un autre
  message, « Identifier 'M' has already been declared ». Deux scripts de
  DuckDuckGo s'arrêtent sur « `M` is already declared » ; la construction
  exacte n'est pas relevée.
- Commentaires à la HTML : `<!--`, et `-->` en début de ligne (annexe B),
  que Chrome accepte dans un script classique, donnent « unexpected `<` ».
  C'est sans doute l'erreur d'un script en ligne de Dailymotion, en 2:5.

Vérification : tests de `nav-engine` (les enregistrements de chaque
script d'une page et le statut de sa réponse), de `nav-cli` (le rapport
écrit par `--script-report`, l'option refusée sans `scripts`, un relevé
de deux pages locales et son résumé réécrit à l'identique par
`summarize`), et de `nav-corpus` (lecture des rapports et des relevés,
regroupement des messages, classement des causes, premiers échecs,
partage entre vraies pages et murs). Les tableaux de tous les sites du
résumé réécrit sont identiques à ceux du premier, la colonne « Vraie
page » en plus.

## 6. Invariants

1. L'AST n'est jamais la représentation runtime.
2. Le snapshot contient l'IR, pas seulement la display list.
3. Une mutation de style, de classe ou de DOM ne reparse pas le CSS.
4. Une mutation de feuille de style ne reparse que la règle modifiée.
5. Les IDs doivent rester valides quand le DOM devient mutable (tombstones ou
   générations).
6. L'invalidation commence conservatrice, puis se raffine avec les mesures.
7. JavaScript dans le moteur seulement sur option, désactivé par défaut,
   jusqu'à ce que le cache statique (M2) soit fait et sache traiter les pages
   dont les scripts changent le contenu. Le compilateur et les liaisons DOM
   restent dans des crates à part (M6a, M6t). Amendé le 12 décembre 2026 : la
   première version interdisait tout branchement avant M2 ; le cache est une
   optimisation, pas une condition pour que les pages fonctionnent, et une
   page à scripts se met de toute façon mal en cache (y garder l'état d'avant
   les scripts, ou ne pas la mettre en cache).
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
| 2026-12-11 | `10b3088` | M6a | Crate `nav-js` : inférence par signature d'appel, IR typé, réutilisation des spécialisations chaîne, `nav-js bench` | répartition dynamique −100 % sur 6 charges monomorphes, −81 % sur la charge à union ; temps 0,92× à 1,09× (interprète contre interprète) ; compilation 12 à 30 µs |
| 2026-12-11 | `10b3088` | M6b | Code natif Cranelift pour les spécialisations numériques et booléennes ; `unsafe` limité à `nav-js/src/native.rs` | `fib` 87,5× (38,3× compilation comprise), `numeric-loop` 22,3× (20,0×), `collatz` 26,5× (20,2×) ; génération 0,2 à 0,7 ms ; chaînes et unions inchangées |
| 2026-12-11 | `5b9266c` | M6c | Objets et tableaux, comptage de références et passe de cycles, `nav-js batch` | 2 000 programmes à objets identiques à Node.js ; `cycles` : 40 000 objets récupérés, pic 4 098, aucune fuite ; code à objets interprété, 0,8× à 0,9× de la référence |
| 2026-12-11 | `331d640` | M6d | Fonctions comme valeurs : fermetures en cellules comptées, `this`, `call`/`apply`/`bind`, passe de résolution des noms | 2 000 programmes à fermetures identiques à Node.js ; `closures` : pic 7 objets, aucune fuite ; `fib` toujours ×101 |
| 2026-12-11 | `bf5a597` | M6e | Bibliothèque de base : `Math`, chaînes, tableaux, `Object`, nombres, `JSON`, `console`, TimSort de V8 | 272 cas et 2 000 programmes aléatoires identiques à Node.js, tris incohérents compris ; `library` 24 ms (V8 1,8 ms) |
| 2026-12-11 | `fcef341` | M6f | Opérateurs (`==`, `**`, bit à bit, `??`, `?.`), gabarits, `do`, `switch`, étiquettes, `var`, `in`, `delete` | 207 cas et 1 999 programmes aléatoires sur 2 000 identiques à Node.js (le dernier : limite de pas contre longueur de chaîne) ; concaténations longues facturées aux pas |
| 2026-12-11 | `e791d60` | M6g (4b) | Accès aux propriétés par une seule fonction qui reçoit l'interprète | aucun changement de comportement, cinq comparaisons à Node.js identiques |
| 2026-12-11 | `6ce256a` | M6g (4c) | Chaînes de prototypes, accesseurs, attributs de propriétés, `Object.create`, `defineProperty`, `__proto__` | 116 cas identiques à Node.js ; `objects` 26 → 32 ms |
| 2026-12-11 | `1d43c58` | M6h (4d) | `throw`, `try`/`catch`/`finally`, erreurs, `new`, `instanceof` | 252 cas et 3 250 programmes aléatoires identiques à Node.js |
| 2026-12-11 | `8c19387` | M6h (4d, suite) | `stack` paresseux, `console.log` des erreurs, `constructor` des prototypes intégrés | 292 cas identiques à Node.js |
| 2026-12-11 | `30579b6` | M6i (4e) | Classes, `extends`, `super`, champs, membres statiques, paramètres de reste, `new.target` transmis | 231 cas et 3 200 hiérarchies aléatoires identiques à Node.js |
| 2026-12-12 | `b763292` | M6j (4f) | Déstructuration, étalement, paramètres par défaut, `for…of`, `for…in` | 256 cas et 3 200 programmes aléatoires identiques à Node.js (types d'erreurs) |
| 2026-12-12 | `c99c886` | M6k | Conversions par le `toString` et le `valueOf` du script | 81 cas identiques à Node.js |
| 2026-12-12 | `dca4709` | M6l (5, première moitié) | Promesses et microtâches (travail d'un agent, fusionné) | 368 cas et 15 300 programmes aléatoires identiques à Node.js |
| 2026-12-12 | `6fa5b81` | M6m | `Map` et `Set` (travail d'un agent, fusionné) | 406 cas et 5 300 programmes aléatoires identiques à Node.js |
| 2026-12-12 | `378a128` | M6n (5) | `async`/`await` par cadres repris | 104 cas et 3 200 programmes aléatoires identiques à Node.js |
| 2026-12-12 | `4078388` | M6m | `for…of`, étalement et `Array.from` sur `Map` et `Set` | 55 cas identiques à Node.js |
| 2026-12-12 | `09d9149` | M6o (3) | Expressions régulières (travail d'un agent, fusionné) | 753 cas et 60 000 programmes aléatoires identiques à Node.js |
| 2026-12-12 | `c0d33de` | M6o | Littéraux `/…/` | 111 cas identiques à Node.js |
| 2026-12-12 | `063f051`…`a4ffffa` | M6p | Objets itérateurs, `matchAll` (travail d'un agent) | 298 cas et 12 300 programmes aléatoires identiques à Node.js ; après fusion, interprète de référence environ 5 % plus lent sur `fib` (50–51 contre 53–54 ms, versions alternées), le reste dans le bruit de la machine |
| 2026-12-12 | `91dac33` | M6q (6a) | Royaume de plusieurs scripts, monde ouvert | 86 suites de scripts identiques à Node.js ; bancs inchangés |
| 2026-12-12 | `6a47fac` | M6r (6b) | Minuteries et tâches sur l'horloge virtuelle d'un royaume | 36 cas identiques à Chromium |
| 2026-12-12 | `ab1de0b` | M6s (6c) | Objets et fonctions de l'hôte, enveloppes, poignées | tests d'hôte identiques dans les deux interprètes, aucune fuite |
| 2026-12-12 | `5de8f80`, `c187381` | M6t (6d) | Crate `nav-dom-js` : premières liaisons DOM, `innerHTML` en écriture | 43 cas identiques à Chromium |
| 2026-12-12 | `a5de4b2` | M6u (6e) | Événements : écouteurs, distribution, `click()` | 21 cas identiques à Chromium ; 5 000 clics dans 3 000 objets |
| 2026-12-14 | `405e36d` | M6v (6f) | Scripts dans le moteur et le visualiseur, sur option | tests du moteur avec `scripts` ; bancs de `nav-js` inchangés |
| 2026-12-14 | `646eff0` | M6w (6g) | Objet global, `window`, noms cherchés à l'exécution | 113 suites identiques à Node.js ; YouTube : 42 → 16 scripts en échec |
| 2026-12-14 | `1ca2b4e` | M6x | `arguments`, `Object.defineProperties`, noms Unicode | 37 cas identiques à Node.js |
| 2026-12-14 | `f40d9ef`, `585ef75` | M6y | `Date` en UTC : constructeur, `parse`, `UTC`, accesseurs, formats, horloge des royaumes (travail d'un agent) | 925 cas et 5 300 programmes aléatoires identiques à Node.js ; 20 000 chaînes mutées sans différence ; interprète typé et code natif inchangés, interprète de référence 5 à 6 % plus lent sur `fib`, `numeric-loop` et `collatz`, cause non isolée |
| 2026-12-14 | `d8275ef`, suivant | M6aa | Symboles : valeurs, clés, `Symbol`, `[Symbol.iterator]` intégrés, noms calculés, échappements dans les noms, messages d'itération de V8 | 223 cas identiques à Node.js ; interprète de référence 3 à 8 % plus lent sur les bancs numériques, IR typé 0 à 5 %, natif inchangé (versions alternées) |
| 2026-12-14 | — | M6ab | Gestionnaires d'événements `on…`, symboles que le moteur ne lit pas | 37 cas identiques à Chromium ; YouTube : 14 scripts en échec, autres causes |
| 2026-12-14 | — | M6ab | `Object.getOwnPropertyDescriptor`, prototype des fonctions du script (`setPrototypeOf`, `__proto__`), `bind` qui garde le prototype de sa cible | 31 cas identiques à Node.js |
| 2026-12-14 | — | M6y | Fusion de `Date` avec les symboles : conversions des symboles, `Symbol.prototype[Symbol.toPrimitive]` des objets qui en héritent, receveurs symboles, `Date.prototype[Symbol.toPrimitive]` refusé | 948 cas de dates et 235 de symboles identiques à Node.js |
| 2026-12-14 | `31d666a`…`d226a4b`, `1eb7f93` | M6z | Chemins courts : propriétés de données de l'IR typé avec un indice par site, `+` et comparaisons de deux nombres, vecteurs d'appel réutilisés, `%` entier en code natif, entiers écrits sans formatage flottant, hachage des adresses de la passe des cycles, charges « page » du banc (travail d'un agent) ; à la fusion, symboles exclus des chemins courts et clés écrites sans `Rc` | 118 cas identiques à Node.js dans les trois exécutions ; IR typé `fib` 44 → 32 ms, `library` 27 → 15 ms, `closures` 34–35 → 24 ms, `union-loop` 75 → 52 ms ; natif `collatz` 2,2 → 1,6 ms ; interprète de référence 4 à 9 % plus lent sur `fib`, `numeric-loop` et `collatz`, cause non isolée (versions alternées) |
| 2026-12-14 | — | M6ac | `performance.timing` sur l'horloge du royaume, instants de `DOMContentLoaded` et `load` ; redirections, connexion chiffrée et `toJSON` refusés | 11 cas identiques à Chromium ; YouTube : toujours 12 scripts en échec, plus aucun sur `timing` (les trois vont plus loin et s'arrêtent sur `document.visibilityState` et deux fois `postMessage`) |
| 2026-12-14 | — | M6ad | `createElementNS` (espaces HTML, SVG, MathML, `null` et autres ; classes `SVGElement` et `MathMLElement` ; `namespaceURI`, `prefix`, `localName`), `createEvent` (`Event` et ses alias, `MouseEvent(s)`), `initEvent`, `dispatchEvent`, `timeStamp` sur l'horloge du royaume ; préfixes, `DOMException`, options, autres interfaces d'événements et sélecteurs près d'un élément hors HTML refusés | 44 cas identiques à Chromium, 511 membres relevés, 84 refus ; YouTube : toujours 12 scripts en échec, plus aucun sur `createElementNS` ni `createEvent` (à leur place : `animate` d'`Element` et `navigator` de la fenêtre) |
| 2026-12-14 | — | M6ae | `innerWidth`, `innerHeight`, `scrollX`/`scrollY`, `pageXOffset`/`pageYOffset`, `devicePixelRatio` propres à la fenêtre et `[Replaceable]` (`Host::replaceable`), donnés par l'embarqueur (`Viewport`, `nav-cli`, `nav-viewer`) ; `resize` ; microtâches entre les écouteurs des événements de l'embarqueur ; membres de l'hôte appelés sur `undefined`/`null` ; `outerWidth`, `screen*`, `visualViewport`, tailles fractionnaires refusés ; conception de `clientWidth`, non faite | 16 cas identiques à Chromium, 27 refus ; YouTube : 11 scripts en échec (12 avant), plus aucun sur `innerWidth`, `clientWidth` reste |
| 2026-12-14 | — | M6af | Objets d'interface des classes de l'hôte (`Interface`, constantes, statiques, `[LegacyUnforgeable]`), `Symbol.toStringTag` des prototypes, détenteur dans les messages, `HTMLDocument`, `UIEvent`, `PointerEvent`, `WindowProperties` et 148 interfaces `HTML…Element`/`SVG…Element` par nom d'élément, `new Event`/`Text`/`Comment`, membres de Chromium refusés par différence, ~900 globaux de la fenêtre refusés | 37 cas identiques à Chromium, 31 refus ; YouTube : toujours 11 scripts en échec (`IntersectionObserverEntry` et `trustedTypes`, désormais refusés, remplacent `IntersectionObserver` et un `postMessage`) |
| 2026-12-14 | — | M6ag | Constructeur nommé `Image` (`Host::named_constructors`), attributs `width`/`height` convertis comme Chromium ; `src`, `load`/`error` sur les images et l'état du chargement refusés ; conception du chargement des images, non faite | 5 cas identiques à Chromium, 17 refus ; YouTube : 11 scripts en échec, celui d'`Image` s'arrête désormais sur `src` d'`HTMLImageElement` |
| 2026-12-15 | — | M6ah | `visibilityState`, `hidden`, `webkitVisibilityState`, `webkitHidden` donnés par l'embarqueur (`Visibility`, `PageLoader::with_visibility`, `nav-cli`, `nav-viewer`), fixes pour la vie de la page ; `navigator` et l'interface `Navigator` : chaînes fixées par HTML, `webdriver`, `pdfViewerEnabled`, `doNotTrack`, `javaEnabled()`, `platform` sous Windows, `userAgent` et `appVersion` (l'en-tête `User-Agent` que `nav-net` envoie, désormais public), `onLine` d'après le `Fetcher`, `cookieEnabled` faux ; changement de visibilité, `vendor`, langues, matériel et les autres membres de Chromium refusés | 12 cas identiques à Chromium (6 de visibilité, 6 de `navigator`), 34 refus ; YouTube : toujours 11 scripts en échec, plus aucun sur `visibilityState` ni `navigator` (à leur place : `userAgentData` de `Navigator` et le global `CustomEvent`) |
| 2026-12-15 | `02ec1a5`, `6732219`, `ed7aa8a`, `bfde01a` | M6ai | Chaînes à demi-paires seules : seconde forme canonique `JsValue::IllFormed` (unités UTF-16), `Value::IllFormedString` public ; littéraux, concaténation qui refait les paires, méthodes de chaînes par unités, `isWellFormed`/`toWellFormed`, `encodeURI`/`encodeURIComponent`, `JSON`, `console.log`, `join`, clés de `Map`/`Set` ; expressions régulières faites de telles chaînes, sujets et résultats ; avec `u`, recherche unité par unité comme V8 ; clés de propriétés, casse et messages qui les montreraient refusés | 400 cas et 400 programmes aléatoires identiques à Node.js, 37 refus, 16 000 programmes de plus sans écart ; IR typé et natif inchangés, interprète de référence 0 à 10 % plus rapide (chemins courts des nombres dans `+` et les comparaisons) ; YouTube : le script principal passe le lexeur (littéral `goog.i18n.bidi`) et s'arrête sur une fonction génératrice |
| 2026-12-15 | — | M6aj | `trustedTypes` : `TrustedTypePolicyFactory`, politiques, `TrustedHTML`/`TrustedScript`/`TrustedScriptURL` transitoires, `isHTML` et ses sœurs, `emptyHTML`, `defaultPolicy`, puits `innerHTML` et `setAttribute` qui prennent la chaîne propre ; en-têtes `Content-Security-Policy` gardés par `nav-net` et donnés à la page (`Page::set_response`), `<meta>` de la tête lus ; sous `require-trusted-types-for` (celle de YouTube), un puits sans sa valeur sûre refusé ; sous `trusted-types`, `createPolicy` refusé ; `getAttributeType`, `getPropertyType`, `getTypeMapping` refusés | 21 cas identiques à Chromium (17 sans politique, 4 sous `require-trusted-types-for`), 21 refus ; YouTube : toujours 11 scripts en échec, plus aucun sur `trustedTypes` (celui-ci s'arrête désormais sur `postMessage` de `Window`) |
| 2026-12-15 | — | M6ak | `CustomEvent` : constructeur, `detail`, `initCustomEvent`, `createEvent('CustomEvent')`, distribution ; `detail` tenu par l'enveloppe (`HostContext::hold`, `held`, `receiver` de `nav-js`) | 11 cas identiques à Chromium, 3 refus ; YouTube : toujours 11 scripts en échec, plus aucun sur `CustomEvent` (celui-ci s'arrête désormais sur le global `DocumentFragment`) |
| 2026-12-15 | — | M6al | `navigator.userAgentData` dans un contexte sûr : `NavigatorUAData`, `brands` (tableau gelé), `mobile`, `platform` sous Windows, `toJSON`, `getHighEntropyValues` (`uaFullVersion`, `fullVersionList`, `bitness`, `wow64`, `model`) résolu par une tâche ; `isSecureContext` ; URL du document donnée à la page (`Response::url`), `userAgentData` retiré hors contexte sûr ; marque de l'embarqueur (`Brand`, `BRAND` et `VERSION` de `nav-net`) ; `nav-js` : objets, tableaux, promesses, itération, tâches de l'hôte, méthodes qui rendent une promesse, tableaux gelés dont toute modification est refusée ; `platformVersion`, `formFactors`, `architecture` refusés | 12 cas identiques à Chromium, 21 refus ; YouTube : 10 scripts en échec (11 avant), plus aucun sur `userAgentData` |
| 2026-12-15 | — | M6am | `IntersectionObserver` et `IntersectionObserverEntry` : interfaces, constructeur et ses contrôles, marges (sous-ensemble lu par Nav), seuils en simple précision, `thresholds` gelé, `root`, `delay`, `trackVisibility`, `unobserve`, `disconnect`, `takeRecords` ; `observe` d'un élément refusé (mise en page) | 12 cas identiques à Chromium, 36 refus ; YouTube : 9 scripts en échec (10 avant), plus aucun sur `IntersectionObserverEntry` |
| 2026-12-15 | — | M6an | `Blob` de chaînes et de blobs : constructeur, `endings`, `type`, `size`, `slice` (`[Clamp]`), `text()` (UTF-8, réglé à la fin de la tâche courante, `HostContext::queue_task_later` de `nav-js`) ; tampons et vues typées, `arrayBuffer`, `bytes`, `stream`, `textStream` refusés | 12 cas identiques à Chromium, 9 refus ; YouTube : toujours 9 scripts en échec, plus aucun sur `Blob` (celui-ci s'arrête désormais sur le global `ArrayBuffer`) |
| 2026-12-15 | — | M6ao | `window.postMessage` vers la même fenêtre : surcharges, options, cibles comparées à l'origine de la page (crate `url`), messages primitifs, `MessageEvent` livré par une tâche ; écouteurs d'un événement ciblant la fenêtre appelés dans l'ordre d'ajout ; clonage des objets, `transfer`, cibles invalides ou opaques refusés | 12 cas identiques à Chromium, 21 refus ; YouTube : toujours 9 scripts en échec, plus aucun sur `postMessage` (les deux s'arrêtent désormais sur `style` d'`HTMLElement`) |
| 2026-12-15 | — | M6al, M6ao | `Realm::advance` borné à 10 000 tâches à un même instant (des tâches de l'hôte qui se mettent en file sans fin, des messages qui s'envoient l'un l'autre, ne bloquent plus l'embarqueur) ; balayage des tableaux gelés étendu (`++`, `+=`, déstructuration, `for…of`) | une page à messages sans fin rend la main sur une erreur de limite ; tests `nav-js` et `nav-dom-js` |
| 2026-12-15 | `990dfb2`, suivant | M6ap | Mesure sur un corpus de 110 sites : `Page::script_records` et `ScriptObserver` (issue de chaque `<script>`, des événements, des minuteries et de la mise en place), statut de la réponse dans `Source`, `nav --script-report`, binaire `nav-corpus` (un processus par site, temps limite, résumé) ; totaux, causes de refus et premier blocage comptés d'abord sur les vraies pages (2xx, sans titre de mur, au moins 2 Ko), puis sur tous les sites | 83 vraies pages sur 110 ; 49,8 % de leurs 2 497 scripts exécutés jusqu'au bout (19,0 % des octets), 39,3 % refusés ; premier blocage `currentScript` sur 8 pages ; trois bogues de l'analyseur relevés (`in` dans une tête de `for`, redéclarations légales, commentaires `<!--`) ; aucun temps limite ni arrêt de `nav` |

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
