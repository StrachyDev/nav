# Corpus de sites

Une mesure répétable de « combien du Web Nav exécute » : les pages d'accueil
d'une liste fixe de sites, chargées par `nav` avec ses scripts, et ce qu'il
advient de chaque script. Elle sert à choisir le travail suivant sur des
chiffres plutôt que sur un seul site. La méthode est aussi décrite dans
`docs/compilation.md` (M6ap).

## La liste

`sites.txt` : 110 pages d'accueil, 72 sites mondiaux et 38 français, une URL
par ligne (les lignes vides et celles qui commencent par `#` sont sautées).
**Elle ne change pas**, pour que deux relevés se comparent ; une autre liste
irait dans un autre fichier, et son relevé le dirait.

## Lancer un relevé

```sh
cargo build --release -p nav-cli --features scripts
target/release/nav-corpus run corpus/sites.txt <dossier> --label "<commit mesuré>"
```

Options : `--jobs` (chargements à la fois, 6 par défaut), `--timeout`
(secondes par site, 150 par défaut), `--nav` (le binaire `nav` à lancer,
celui d'à côté par défaut, construit avec la fonctionnalité `scripts`).

Dans `<dossier>` : `reports/NNN.tsv`, le rapport du site de rang `NNN` ;
`reports/NNN.stderr`, ce que `nav` a écrit sur sa sortie d'erreur ;
`runs.tsv`, comment chaque `nav` s'est terminé et en combien de temps ;
`summary.md`, le résumé. `nav-corpus summarize <dossier>` réécrit le résumé
à partir des rapports, sans rien recharger.

Le résumé daté va dans `results/AAAA-MM-JJ.md`. Les rapports et les sorties
d'erreur restent hors du dépôt : ils citent les URL des scripts et ce que
les pages écrivent dans leur console.

## Méthode

- **Un processus par site.** `nav-corpus` lance `nav <url> --script-report
  <fichier>` pour chaque site, six à la fois, et l'arrête au bout de 150 s ;
  une boucle sans fin, une panique ou un débordement de pile sur un site ne
  touchent pas les autres. Aucun nouvel essai, aucun cookie gardé, aucune
  connexion, aucun formulaire.
- **Ce que charge `nav`.** La page d'accueil telle que listée, avec le
  User-Agent de Nav (`Mozilla/5.0 (compatible; Nav/…)`) et son chargement
  habituel : le document, ses scripts dans l'ordre (un `src` à la fois),
  puis ses feuilles de style et ses images. Rien n'est rendu (`--out` n'est
  pas donné) ; la mise en page et l'affichage de l'arbre se font, mais leur
  sortie est jetée et le rapport est clos avant eux.
- **Le rapport.** Une ligne par enregistrement, écrite pendant que les
  scripts s'exécutent : le début de chaque tâche, puis son issue. Un site
  arrêté au temps limite, ou un `nav` mort en route, nomme donc le script
  qui tournait. Le format est décrit en tête de
  `crates/nav-cli/src/report.rs` ; les enregistrements viennent de
  `Page::script_records` (`nav-engine`).
- **Ce qui est un script.** Chaque élément `<script>` HTML du document tel
  que servi, à son rang dans l'ordre de l'arbre. **Comptés** : les scripts
  classiques, en ligne ou par `src`, et les modules, que Chrome exécute.
  **Hors compte**, listés à part : les scripts `nomodule` et les blocs de
  données (`type` qui n'est pas JavaScript : `application/ld+json`,
  `importmap`, `text/template`…), que Chrome n'exécute pas non plus.
- **Issues d'un script** : exécuté jusqu'au bout ; refusé (`Unsupported`,
  Nav ne sait pas faire exactement comme Chrome et s'arrête) ; exception
  refusée faute d'événement `error` (un refus qui tient lieu d'exception,
  compté à part pour ne pas masquer les autres) ; exception non rattrapée
  (`Uncaught`) ; limite (`Limit`) ; erreur de syntaxe pour Nav (`Syntax`) ;
  erreur interne (`Internal`) ; ou non exécuté : module, `src` en erreur
  HTTP (Chrome ne l'exécute pas non plus), `src` impossible à charger,
  royaume non démarré ou arrêté par une panique, ou en cours au temps
  limite.
- **Hors des scripts** : `DOMContentLoaded`, `load`, les minuteries dues à
  0 ms, la mise en place de la page, et les exceptions qu'un écouteur ou
  une minuterie lève et que Nav signale avant de continuer (comme Chrome).
  Elles n'entrent pas dans le compte des scripts, mais dans celui des
  erreurs et des exceptions.
- **Regroupement.** Les messages de Nav nomment leur cause entre accents
  graves (« the global `ArrayBuffer` is not supported yet ») : ils sont
  gardés tels quels, URL remplacées par `[url]`. Les messages d'exceptions
  perdent les noms et les valeurs du script : chaînes entre guillemets
  vidées (`'…'`), sujet de `… is not defined`, `… is not a function`
  remplacé. Les causes de refus sont classées par nombre de sites qu'elles
  bloquent, puis de scripts.
- **Premier échec.** Une exception est le « premier échec » de sa page quand
  rien n'y avait échoué avant elle (script, écouteur, chargement, module) ;
  les autres peuvent n'être que la suite d'un refus (une fonction jamais
  déclarée). Ce sont les premières qui désignent le mieux des bogues de Nav.
- **Vraies pages.** Un mur anti-robots exécute ses propres scripts, pas
  ceux du site : le résumé compte donc deux fois, d'abord sur les sites qui
  ont servi leur vraie page (rapport complet, statut 2xx, titre sans indice
  de défi, de consentement ou d'erreur, HTML d'au moins 2 Ko ; une
  redirection vers un autre hôte n'exclut pas), puis sur tous les sites.
  Les chiffres à citer sont ceux des vraies pages. Un site arrêté au temps
  limite ou par un arrêt de `nav` n'a pas de page connue : il ne compte
  qu'avec tous les sites.
- **Premier blocage.** Pour chaque vraie page, le premier échec, dans
  l'ordre d'exécution, qui arrête ce que Chrome exécuterait ; le tableau
  les regroupe par cause : celle du haut débloque le plus de pages au pas
  suivant, jusqu'à leur échec suivant.
- **Sites qui n'ont pas servi leur vraie page** (heuristique, à relire) :
  statut hors 2xx, redirection vers un autre hôte, titre de défi, de
  consentement ou d'erreur, HTML de moins de 2 Ko, page non chargée. Une
  redirection seule ne retire pas un site des vraies pages ; à l'inverse,
  un défi servi en 2xx sous un titre ordinaire y reste (colonne « Vraie
  page » du détail par site).

## Ce que le relevé ne mesure pas, ou compte mal

- Seuls les scripts présents dans le HTML servi sont comptés. Ceux qu'un
  script ajoute (`createElement('script')`, `document.write`) ne sont ni
  exécutés ni comptés, alors que Chrome les exécuterait.
- Nav exécute tous les scripts après l'analyse, dans l'ordre du document,
  sans tenir compte d'`async` ni de `defer` ; un script qui lit les éléments
  après lui, ou qui écrit le document, ne se comporte pas comme dans Chrome,
  et une exception peut venir de cet ordre plutôt que du moteur.
- Seules les minuteries dues à 0 ms s'exécutent ; les suivantes, les
  réponses du réseau (`fetch`, `XMLHttpRequest`) et l'interaction ne sont
  pas mesurées.
- « Exécuté jusqu'au bout » ne veut pas dire « comme dans Chrome » : la règle
  d'exactitude le vise, le relevé ne le vérifie pas.
- Une exception signalée est reconnue à sa ligne `Uncaught …` dans la sortie
  de la page : une ligne que la page écrit elle-même et qui commence ainsi
  compterait aussi.
- Les parts en octets ne portent que sur les scripts dont Nav a le texte ;
  un module externe ou un `src` en échec n'a pas de taille connue.
- Les serveurs répondent selon le User-Agent (celui de Nav n'est pas celui
  de Chrome), le pays de l'adresse IP et l'absence de cookies : murs de
  consentement, défis anti-robots, pages nationales. Le résumé les signale
  par heuristique ; il faut les relire. Le 15 décembre 2026, un quart des
  sites n'a pas servi sa vraie page.
- Les sites changent chaque jour : deux relevés de dates différentes ne
  mesurent pas les mêmes pages. Les causes se comparent mieux que les sites
  un à un.
