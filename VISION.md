# Vision du projet — Navigateur natif en Rust

## Motivation

L'objectif de ce projet est de concevoir et développer un moteur de navigateur moderne, léger, performant et multiplateforme, écrit principalement en Rust.

Les navigateurs actuels sont extrêmement puissants et compatibles avec une immense partie du Web, mais leur consommation de ressources peut devenir considérable. Il n'est pas rare qu'un navigateur utilise plusieurs centaines de mégaoctets, voire plusieurs gigaoctets de mémoire vive, même pour des usages relativement simples.

Ce projet part d'une philosophie différente : **ne pas simplement exécuter plus rapidement les opérations d'un navigateur traditionnel, mais éviter autant que possible les opérations inutiles.**

L'idée est de construire un moteur qui analyse les documents Web, en extrait une représentation interne optimisée, puis exploite cette représentation pour effectuer le minimum de travail nécessaire à l'affichage et à l'interaction.

## Objectifs à long terme

Le projet poursuit plusieurs objectifs :

- Développer un navigateur Web autonome capable d'afficher progressivement les sites Web modernes.
- Réduire autant que possible la consommation de mémoire vive, de processeur et de ressources graphiques.
- Compiler et spécialiser certaines parties du contenu Web en code natif lorsque cela est possible et sûr.
- Exploiter les optimisations de compilation anticipée (AOT) et à la volée (JIT).
- Concevoir des structures de données compactes et des mécanismes d'invalidation précis.
- Exploiter efficacement les processeurs multicœurs et les GPU.
- Permettre l'exécution d'applications multiplateformes reposant sur le moteur, sans imposer nécessairement une architecture lourde comme celle d'Electron.
- Maintenir une architecture modulaire, compréhensible et évolutive.

## Philosophie technique

Le projet doit privilégier :

1. La simplicité des structures de données.
2. La maîtrise des allocations et de la durée de vie des ressources.
3. La réduction des copies et des traitements redondants.
4. La compilation et la pré-calculation lorsque les informations sont suffisamment connues.
5. L'exécution dynamique uniquement lorsqu'elle est nécessaire.
6. La séparation stricte entre les données immuables partageables et les données mutables propres à chaque document ou application.
7. La mesure des performances plutôt que les optimisations intuitives.

La compatibilité Web est un objectif progressif. Il ne faut pas chercher à reproduire immédiatement toutes les fonctionnalités des navigateurs existants.

Le développement doit commencer par un sous-ensemble volontairement limité du HTML et du CSS, avec un support JavaScript introduit ultérieurement.

## Stratégie de développement

Le projet doit être construit par étapes indépendantes, chacune disposant de tests automatisés et de critères de validation.

La première version doit être capable de lire un document HTML statique, de le transformer en représentation interne, de calculer sa disposition et de l'afficher correctement.

Les fonctionnalités supplémentaires seront introduites progressivement, sans compromettre les fondations précédentes.

Les performances doivent être mesurées dès les premières étapes, mais la priorité initiale est de construire un moteur correct, déterministe, testable et compréhensible.

## Plateformes visées

L'architecture doit anticiper une prise en charge future de :

- Linux
- Windows
- macOS
- Android
- iOS

La portabilité ne doit cependant pas imposer prématurément une abstraction complexe. Le premier environnement de développement et de validation sera Linux.

## Principe fondamental

Il ne s'agit pas de construire immédiatement un concurrent de Chromium ou Firefox.

Il s'agit de construire progressivement un moteur de rendu et d'exécution dont chaque composant est compris, maîtrisé, mesuré et optimisé.

La qualité de l'architecture et la compréhension du fonctionnement interne priment sur la quantité de fonctionnalités implémentées.
