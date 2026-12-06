# Nav

Moteur de navigateur natif en Rust.

Le projet vise à terme un moteur léger, mesuré et compréhensible, capable de lire du HTML statique, de construire une représentation interne, de calculer une disposition et de l'afficher. La vision complète et les principes directeurs sont décrits dans [`VISION.md`](VISION.md).

## État actuel

Le dépôt contient les **fondations techniques** du projet, pas encore un navigateur fonctionnel :

- workspace Cargo ;
- chargement d'un fichier HTML local en UTF-8 ;
- DOM minimal en arène (`nav-dom`) avec liens parent/enfants/frères et mutations ;
- parsing HTML5 (`nav-html`) via `html5ever`, avec adaptation vers `nav-dom` ;
- orchestration chargement + parsing via `nav-engine::Page` ;
- CLI de diagnostic `nav` qui affiche l'arbre DOM ;
- tests automatisés ;
- script de vérification locale, Rustfmt et Clippy.

Ne sont pas encore implémentés : CSS, disposition, rendu, réseau et JavaScript. Le parseur produit déjà un DOM, mais la CLI et le moteur ne sont pas encore reliés à cette étape de parsing. Ces étapes seront ajoutées progressivement, avec des tests et des critères de validation propres.

## Prérequis

- Rust stable, version minimale provisoire : **1.99** ;
- Linux est la première plateforme de développement et de validation.

La toolchain stable est décrite dans [`rust-toolchain.toml`](rust-toolchain.toml).

## Structure

```text
.
├── Cargo.toml                  # workspace
├── LICENSE                     # Mozilla Public License 2.0
├── crates/
│   ├── nav-engine/             # bibliothèque du moteur, sans interface graphique
│   ├── nav-dom/                # arène DOM, NodeId et opérations d'arbre
│   ├── nav-html/               # parsing HTML5 vers nav-dom
│   └── nav-cli/                # binaire `nav`, point d'entrée de diagnostic
├── docs/architecture.md        # proposition d'architecture et règles techniques
├── docs/licences.md            # synthèse des obligations de licence
├── scripts/check.sh            # vérification locale complète
└── VISION.md                   # vision du projet
```

Le détail des responsabilités, des structures de données et des choix techniques se trouve dans [`docs/architecture.md`](docs/architecture.md).

## Commandes

Compiler le workspace :

```sh
cargo build --workspace
```

Lancer la CLI sur un fichier local :

```sh
cargo run -p nav-cli -- chemin/vers/page.html
```

La CLI affiche la taille de la source, le mode de compatibilité, le nombre
d'erreurs de parsing et l'arbre DOM indenté. Les erreurs récupérables sont
écrites sur la sortie d'erreur.

Exécuter les tests :

```sh
cargo test --workspace
```

Vérifier le formatage et les lints :

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
```

Exécuter toutes les vérifications locales (formatage, lints, tests, build release) :

```sh
./scripts/check.sh
```

Construire en mode release :

```sh
cargo build --workspace --release
```

Aucune CI distante n'est configurée. Le script `scripts/check.sh` peut être exécuté à la main et réutilisé plus tard par une forge, un serveur auto-hébergé ou un simple hook local.

## Limites volontaires de cette étape

- Un seul fichier local est accepté.
- Le contenu doit être en UTF-8.
- La CLI charge et parse la page, puis affiche un résumé et l'arbre DOM.
- Aucun style CSS, aucune disposition et aucun rendu ne sont encore appliqués.
- La seule dépendance externe de production est `html5ever` (MIT OR Apache-2.0).
- Les contenus de `<template>` sont stockés comme enfants ordinaires du template.
- Les espaces de noms des éléments sont conservés, mais pas encore ceux des attributs.

Ces limites sont explicites afin d'éviter d'introduire des fonctionnalités fictives ou des abstractions prématurées.

## Licence

Le code original de Nav est distribué sous **Mozilla Public License 2.0** (MPL-2.0). Le texte complet se trouve dans [`LICENSE`](LICENSE).

Les implications de cette licence et des dépendances futures sont résumées dans [`docs/licences.md`](docs/licences.md). Ce document est une synthèse technique, pas un avis juridique.
