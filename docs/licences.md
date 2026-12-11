# Licences et dépendances

> Ce document est une synthèse technique destinée à guider les choix du projet.
> Il ne constitue pas un avis juridique. Pour une distribution commerciale ou
> un montage contractuel complexe, faites valider la situation par un juriste.

## Le principe de base

Une licence n'est pas une question de prix : c'est l'ensemble des droits
accordés sur le code. Un projet sans fichier `LICENSE` n'est pas « libre de
droits » par défaut ; le droit d'auteur s'applique et les tiers n'ont pas le
droit de réutiliser ou de redistribuer le code au-delà de ce que la loi permet.

Le code original de Nav est distribué sous **MPL-2.0**. Le texte officiel se
trouve dans [`LICENSE`](../LICENSE), et chaque fichier source porte la notice
de l'Exhibit A de la licence.

## Licences des dépendances

Le projet utilise aujourd'hui `html5ever` pour le parsing HTML5, `cssparser`
pour la syntaxe CSS, `image` pour le décodage des images, `fontdue` pour le
rendu du texte, `url`, `encoding_rs`, `ureq` et `rustls` (avec `ring` et
`webpki-roots`) pour le chargement réseau, et `winit`/`softbuffer`/`arboard`
pour le navigateur fenêtré. Les
licences des dépendances utilisées et étudiées pour la suite sont les suivantes :

| Dépendance | Licence | Famille |
|---|---|---|
| `html5ever` | MIT OR Apache-2.0 | permissive |
| `image` | MIT OR Apache-2.0 | permissive |
| `fontdue` | MIT OR Apache-2.0 OR Zlib | permissive |
| `softbuffer` | MIT OR Apache-2.0 | permissive |
| `winit` | Apache-2.0 | permissive |
| `url` | MIT OR Apache-2.0 | permissive |
| `ureq` | MIT OR Apache-2.0 | permissive |
| `rustls` | Apache-2.0 OR ISC OR MIT | permissive |
| `ring` | Apache-2.0 AND ISC | permissive (les deux licences s'appliquent) |
| `rustls-webpki`, `untrusted` | ISC | permissive |
| `webpki-roots` (racines de confiance Mozilla) | CDLA-Permissive-2.0 | permissive, licence de données |
| `encoding_rs` | (Apache-2.0 OR MIT) AND BSD-3-Clause | permissive avec clause de non-endossement |
| `arboard` | MIT OR Apache-2.0 | permissive |
| `clipboard-win` (dépendance Windows d'`arboard`) | BSL-1.0 | permissive |
| `subtle` (dépendance de `rustls`) | BSD-3-Clause | permissive avec clause de non-endossement |
| `icu_*`, `zerovec`, `yoke`, `tinystr`… (dépendances d'`url` via `idna`) | Unicode-3.0 | permissive, licence de données et logiciels Unicode |
| `wgpu` | MIT OR Apache-2.0 | permissive |
| Police `Noto Sans` (asset) | SIL Open Font License 1.1 | permissive |
| `vello`, `cosmic-text`, `parley`, `swash` | MIT OR Apache-2.0 | permissive |
| `criterion`, `divan`, `cargo-deny` | MIT OR Apache-2.0 | permissive |
| `cssparser` | MPL-2.0 | copyleft faible, au niveau du fichier |
| `selectors` | MPL-2.0 | copyleft faible, au niveau du fichier |
| `lightningcss` | MPL-2.0 | copyleft faible, au niveau du fichier |
| `tiny-skia` | BSD-3-Clause | permissive avec clause de non-endossement |
| `markup5ever_rcdom` | MIT OR Apache-2.0 | permissive, mais DOM de test non supporté |
| `cranelift-*`, `regalloc2`, `target-lexicon`, `wasmtime-internal-*` (code natif de `nav-js`) | Apache-2.0 WITH LLVM-exception | permissive ; l'exception LLVM dispense de reproduire la mention dans les binaires |
| `region` (dépendance de `cranelift-jit`) | MIT | permissive |
| `foldhash` (dépendance de `cranelift-codegen`) | Zlib | permissive |
| `mach2` (dépendance macOS de `region`) | BSD-2-Clause OR MIT OR Apache-2.0 | permissive |
| `anyhow`, `arbitrary`, `gimli`, `hashbrown`, `heck`, `rustc-hash`, `fnv` | MIT OR Apache-2.0 | permissive |
| Corpus `html5lib-tests` (données de test) | MIT | permissive |

### FFmpeg, prévu pour la vidéo (étape 8)

FFmpeg n'est pas une dépendance du workspace : Nav le lancera comme un
programme séparé et lui parlera par des tubes, sans lier sa bibliothèque (voir
`docs/compilation.md`, plan de l'étape 8). Sa licence ne s'étend donc pas au
code de Nav. Elle compte pour le binaire `ffmpeg` lui-même si Nav le
distribue :

- compilé par défaut, FFmpeg est sous LGPL-2.1 ou ultérieure : le distribuer
  oblige à fournir ou proposer son code source, avec les modifications ;
- les options `--enable-gpl` (par exemple `libx264`) le font passer en GPL,
  et `--enable-nonfree` le rend non redistribuable : Nav n'en a pas besoin
  pour décoder, et un binaire distribué avec Nav sera compilé sans elles ;
- les brevets sont une question distincte de la licence : seuls VP9, AV1 et
  Opus, sans redevance, seront activés.

Les licences peuvent changer selon les versions. Il faut vérifier les métadonnées
de la version effectivement verrouillée dans `Cargo.lock`, pas seulement le nom
du crate.

## Ce qu'impliquent MIT et Apache-2.0

Ces licences sont dites **permissives** :

- vous pouvez utiliser, modifier et distribuer le code, y compris dans un
  produit propriétaire ;
- vous devez conserver les mentions de copyright et les textes de licence ;
- Apache-2.0 ajoute une concession de brevet explicite, une clause de
  représailles en cas de poursuite pour brevets, et demande de signaler les
  modifications ;
- si un fichier `NOTICE` est fourni, il doit être conservé ;
- aucune garantie n'est donnée.

La double licence `MIT OR Apache-2.0`, très courante dans l'écosystème Rust,
permet au réutilisateur de choisir l'une ou l'autre.

## Ce qu'implique MPL-2.0

MPL-2.0 est un **copyleft faible au niveau du fichier**. C'est la licence du
code original de Nav et de futures dépendances comme `cssparser`, `selectors`
et `lightningcss`.

Ce que MPL-2.0 permet :

- utiliser le code MPL comme dépendance dans un projet propriétaire ;
- distribuer un « Larger Work » sous vos propres termes ;
- garder les fichiers qui ne contiennent pas de code MPL sous la licence de
  votre choix ;
- lier statiquement ou dynamiquement du code MPL avec votre code.

Ce que MPL-2.0 impose :

- les fichiers MPL restent sous MPL-2.0 ;
- si vous modifiez un fichier MPL et que vous distribuez le logiciel, vous
  devez rendre disponible le code source de ce fichier modifié, sous MPL-2.0 ;
- vous devez conserver les notices de copyright et de licence ;
- si vous distribuez un binaire, vous devez fournir le code source des
  composants MPL dans des conditions raisonnables ;
- la licence inclut une concession de brevet et des obligations de notice.

Ce que MPL-2.0 n'impose pas :

- publier l'intégralité de votre moteur sous MPL ;
- ouvrir vos propres fichiers simplement parce qu'ils utilisent la
  bibliothèque ;
- appliquer un copyleft fort à l'ensemble du produit distribué.

Pour Nav, cela signifie concrètement que :

- si quelqu'un modifie un fichier de Nav et distribue le résultat, il doit
  rendre disponible la version modifiée de ce fichier sous MPL-2.0 ;
- une application plus large qui utilise Nav peut rester sous une autre
  licence, à condition de respecter les obligations MPL pour les fichiers Nav ;
- les contributions au projet restent sous MPL-2.0 ;
- le texte de `LICENSE` et les notices ne doivent pas être retirés.

En pratique, utiliser `cssparser` et `selectors` sans les modifier est simple :
il suffit de conserver les licences et de rendre disponible la source des
crates MPL utilisés. Le point de vigilance est de **ne pas copier du code MPL
dans un fichier qui ne serait pas déjà MPL** : ce fichier deviendrait alors
concerné par MPL. Il vaut mieux les utiliser comme dépendances et, si un
correctif est nécessaire, maintenir un patch MPL séparé.

MPL-2.0 n'est **pas** la GPL : elle n'oblige pas à libérer toute application
qui utilise Nav. Elle n'est pas non plus équivalente à MIT : les fichiers MPL et
leurs modifications restent soumis à des obligations.

## Ce qu'impliqueraient GPL, LGPL ou AGPL

Ces licences sont beaucoup plus contraignantes et ne sont pas recommandées pour
ce projet sauf décision explicite :

- **GPL-3.0** : si vous distribuez un binaire basé sur du code GPL, vous devez
  fournir le code source complet sous GPL. Cela rend difficile un produit
  propriétaire.
- **LGPL** : permet de garder votre code propriétaire dans certaines conditions,
  mais le lien statique propre à Rust complique les obligations de
  relinkage ; c'est un terrain à éviter sans besoin réel.
- **AGPL-3.0** : ajoute des obligations même pour un service réseau. Inadapté
  à un navigateur distribué ou à un service qui ne veut pas publier son code.

Il faut également éviter d'introduire une dépendance GPL/AGPL dans un projet
sous MPL-2.0 sans décision de licence explicite.

## Scénarios concrets

### Nav distribué sous MPL-2.0

Compatible avec toutes les dépendances permissives et avec les dépendances
MPL-2.0, à condition de conserver les notices et de rendre disponibles les
fichiers MPL. Toute version modifiée de Nav distribuée doit rester sous MPL-2.0
pour ses fichiers Nav.

### Produit propriétaire distribué avec des dépendances MPL non modifiées

Possible. Votre code reste propriétaire. Vous devez :

- conserver les notices de licence ;
- inclure les textes de licence des composants MPL ;
- fournir ou référencer la source des composants MPL utilisés ;
- ne pas présenter les auteurs comme garants de votre produit.

### Produit propriétaire avec `cssparser` modifié

Vous devez publier la version modifiée de `cssparser` sous MPL-2.0 lorsque vous
distribuez le produit. Vous pouvez garder le reste du moteur propriétaire.

### Projet qui ne distribue rien

Si le logiciel reste sur votre machine et n'est distribué à personne, les
obligations de publication de source de MPL ne sont généralement pas
déclenchées. Une licence AGPL serait différente pour un service réseau, mais ce
n'est pas le cas ici.

## Recommandations pratiques

1. **Conserver `LICENSE` et les notices de fichiers** dans toute distribution.
2. **Ne pas copier de code MPL dans un fichier non MPL.** Utiliser les crates
   comme dépendances.
3. **Conserver les notices** de copyright et de licence des dépendances.
4. **Documenter les composants MPL** et leur source dans une notice tierce.
5. **Publier les modifications de fichiers Nav** lorsqu'une version modifiée
   est distribuée, sous MPL-2.0.
6. **Éviter GPL/AGPL/LGPL** sans décision explicite.
7. **Vérifier les licences localement** avec `cargo-deny` ou `cargo-about`
   lorsque les dépendances arriveront. Ces outils peuvent tourner hors CI.
8. **Ne pas se fier au seul nom du crate** : vérifier la version verrouillée
   et son fichier de licence.

## État actuel

Le code original de Nav est sous MPL-2.0. Les dépendances externes directes
sont :

- `html5ever` 0.40.1, sous `MIT OR Apache-2.0` ;
- `cssparser` 0.38.0, sous `MPL-2.0` ;
- `image` 0.25.10, sous `MIT OR Apache-2.0` ;
- `fontdue` 0.9.5, sous `MIT OR Apache-2.0 OR Zlib` ;
- `softbuffer` 0.4.8, sous `MIT OR Apache-2.0` ;
- `winit` 0.30.13, sous `Apache-2.0` ;
- `cranelift-codegen`, `cranelift-frontend`, `cranelift-jit`,
  `cranelift-module` et `cranelift-native` 0.138.1, sous
  `Apache-2.0 WITH LLVM-exception`, utilisés par le compilateur JavaScript
  expérimental `nav-js` seulement.

`divan` 0.1.21 (MIT OR Apache-2.0) est utilisé uniquement en dépendance de
développement pour les benchmarks.

Ces licences sont compatibles avec la distribution de Nav sous MPL-2.0 : il
suffit de conserver les mentions de copyright et les textes de licence des
dépendances. `cssparser` étant sous MPL-2.0, ses fichiers doivent rester sous
MPL-2.0 et toute modification publiée de ces fichiers doit être rendue
disponible. Nav l'utilise comme dépendance sans le modifier.

La police `NotoSans-Regular.ttf` (avec ses variantes bold, italic et
bold-italic) embarquée dans `crates/nav-text/assets/` est distribuée sous
licence SIL Open Font License 1.1 ; son texte est conservé dans
`crates/nav-text/assets/LICENSE-Noto.txt`.

Les crates transitives amenées par `html5ever` (`markup5ever`, `tendril`,
`string_cache`, etc.) et par `cssparser` (`cssparser-macros`, `phf`, etc.) sont
sous licences permissives ; elles devront être incluses dans une éventuelle
notice tierce au moment d'une distribution binaire.

Le corpus de test `html5lib-tests` vendorisé sous
`crates/nav-html/tests/data/tree-construction/` est distribué sous MIT. Son
texte de licence est conservé dans ce dossier. Les fichiers `.dat` ne sont
utilisés que par les tests et ne font pas partie du binaire produit.
