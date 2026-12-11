# Introduction

Le web et Internet se sont considérablement améliorés et ont grandement évolués depuis leur début. En revanche, leurs technologies, quant à elle, ont soit stagné, soit n'ont pas réussi à suivre l'évolution du matériel.

React et Electron ont facilité l'accès et le développement d'applications par exemple, et bien d'autres également.

Cependant, on commence à subir les conséquences de ces choix histoires.

HTML, CSS et JavaScript sont d'excellentes technologies, mais, malgré elles, entraînent une consommation de ressources et un ralentissement sur les machines inégalables pour la quantité de travail requis.

Ayant personnellement fait le test avec un site statique simple et sans JavaScript, Firefox prend 550Mo de RAM tandis que mon navigateur, qui supportait toutes les fonctionnalités requises, n'en prenait que 19. Certes, Firefox est un monstre et je suis une goutte d'eau, mais il me semble grotesque de presque multiplier l'usage de ressources par un facteur 30 pour le même service.

Alors, j'ai exploré l'architecture des navigateurs. C'est extrêmement complexe, et à raison. Un navigateur moderne doit pouvoir assurer une énorme quantité de fonctionnalités et comportements :

- assez générique pour supporter tout le web
- assez spécialisé pour être performant
- supporter le réseau
- protéger la machine contre les sites malveillants
- gérer les onglets et éviter qu'ils ne fassent crasher toute l'application
- mettre en cache pour éviter de refaire le même travail
- proposer des outils debug/dev
- etc...

En conséquence, leur structure est colossale et lourde.

Elle comporte notamment des parsers HTML, CSS et JavaScript, un DOM construit en mémoire, beaucoup de caches, des gestions d'erreurs fines, des compatibilités rétroactives, un moteur CSS pour calculer les styles et les appliquer sur tout le DOM, un moteur JavaScript pour exécuter son code, et tellement d'autres.

J'ai peut-être trouvé une alternative.

Et si on considérait le HTML, le CSS et le JavaScript comme des langages à compiler, tout comme on écrirait un programme C ou Rust ? Et si on faisait en sorte de spécialiser chaque site sur lequel nous naviguerions afin d'en extraire chaque pourcent de performance supplémentaire ?

Ce changement de philosophie pourrait radicalement refaçonner notre rapport aux logiciels modernes. Ce que nous avons longtemps considérés comme acquis ; flexibilité, facilité de développement, maintenabilité, extensibilité, ... sont devenus trop lourds et lents. Le principe même d'un compilateur était d'écrire du code de haut niveau puis de le transcrire en code machine exécutable, puis nous avons réalisés qu'il était possible d'ajouter des optimisations à ce même code, et tout un tas d'autres possibilités s'offraient à nous. Nous avons appliqués cette philosophie partout. C, Rust, Java, et tant d'autres langages possèdent cette philosophie. Pourquoi pas le web ?

Ce serait un projet titanesque, pour autant, j'ai une ambition suffisante pour ne serait-ce que croire qu'il
serait réalisable, surtout grâce à l'intelligence artificielle et ses outils modernes pour nous assister grandement dans cette tâche.

Cependant, cela ne veut pas dire que nous devons simplement compiler une page et l'afficher. Le web est devenu intrinsèquement dynamiques, et malheureusement, les sites statiques ont pratiquement disparus (blogs, ...). Ce qui signifie que la page, contrairement à un programme, ne peut pas rester fixe. C'est comme si on devait modifier un programme à l'exécution, après sa compilation.
Cela ne veut pas dire que le plan tombe à l'eau, bien au contraire. Une poignée d'éléments du DOM sont réellement dynamiques. Une majorité ne bougera probablement jamais. Et c'est cette différence que nous pouvons exploiter.

Le dynamisme qu'offre JavaScript est, en revanche, très casse-couilles. Aucune valeur ni aucun type n'est garanti par JavaScript en tant que tel, mais comme un psychologue évaluerait l'état de son client, nous pouvons inférer et déduire les types en analysant le code JavaScript.

Par exemple, si nous avons une fonction :

```js
function add(a, b) {
    return a + b;
}
```

Elle paraît très simple. Et elle l'est. Le soucis, c'est que les combinaisons explosent exponentiellement. Si nous regardons précisément où est utilisé cette fonction, nous pouvons sûrement en déduire des usages spécifiques, et ainsi, optimiser la fonction dans ces cas précis et supprimer la généricité derrière. C'est ce qu'on appelle la monomorphisation par inférence de type (on déduit la fonction et son comportement à partir de son cas d'usage et ses arguments) et du polymorphisme (la même fonction peut avoir plusieurs comportements). Les conversions implicites de JavaScript seraient également pris en compte et gérés explicitement par ce compilateur. Par exemple :

```js
add("Hello! Here is a number: ", 354);
```

Nous pourrions avoir a: String et b: u32, et déduire à l'usage que b sera de toute manière un String, et ainsi supprimer cette fonction et utiliser celle qu'on utilisera partout autre part : a: String et b: String.

En plus, cela supprimerait énormément d'indirections, de vtables, de potentiels cache miss, et le code natif machine serait probablement largement plus performant qu'interpréter le JavaScript.

On garderait un cache performant et simplifié du navigateur en l'optimisant (supprimer des balises réellement inutiles, regrouper des styles ensemble, supprimer du code mort, etc...) et dès qu'un élément mutable est modifié, on n'aurait qu'à recalculer uniquement ce qui en dépend. Un graphe de dépendances intelligemment implémenté pourrait résoudre ce soucis.

Le cache, lorsqu'on quitte le site ou le navigateur, serait stocké sur la machine de l'utilisateur afin de le réutiliser à la prochaine visite.
On pourrait invalider le cache à la moindre mise à jour du site, après un certain temps pour être sûr, ou utiliser d'autres méthodes.
Une possibilité serait notamment d'utiliser les requêtes HTML déjà en place pour se procurer seulement les éléments ayant changés / avec une comparaison de dates, mais nous pourrions aller bien plus loin. Si une seule balise a été modifiée, ou un seul style changé, pourquoi devoir recompiler tout le site ? On chargerait le cache en mémoire, invaliderait le noeud du DOM qui est périmé, reconstruire récursivement le cache à partir de cela, et déjà afficher le site. On aurait une sorte de cache dans le cache. Si une balise haute dans l'arbre s'invalide, on pourrait même repérer le pattern et n'avoir qu'à invalider cette unique balise, en conservant ses descendances qui sont restées inchangées. Pour les styles, on recalculerait celui qui a changé et tout ce dont il dépendait (DOM, autres styles, ...). Pour le JavaScript, on recompilerait intelligement ce qui a changé en essayant au maximum de préserver ce qui est encore à jour.

Ce projet pourrait s'étendre bien au-delà des navigateurs. On pourrait appliquer le même principes à d'autres systèmes et programmes. On pourrait créer une application native très performante et spécialisée pour chaque site web existant (c.f. Discord Phoenix, par exemple), et pouvoir éventuellement le porter sur toutes les plateformes sans avoir à devoir gérer plusieurs codebases.

Ce document ne fait pas office de fiche d'implémentation mais d'une vision concernant le navigateur, avec des conseils ou propositions d'implémentation afin d'éclairer et préciser ce que je dis.
Le modèle proposé n'est pas définitif et est ouvert à tout changement bénéfique.
Il reste énormément de choses que je n'ai pas abordé, mais l'idée principale est là.

Revenir à l'essentiel, par le biais de la compilation, tout en conservant les avantages de ce qu'offre la programmation web moderne.
