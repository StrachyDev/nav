# Nav — js-compiler-0.2

Notes de version, tenues au fil de la version. Branche `js-compiler-0.2`, partie de `js-compiler-0.1` (`4542318`).

## 15 décembre 2026 — La page sait qui elle est

### Nouveautés
- Les pages savent si elles sont affichées : `document.visibilityState`, `hidden`, et les anciens `webkitVisibilityState` / `webkitHidden` répondent comme Chrome.
- La visibilité est donnée par le navigateur au chargement et ne bouge plus ensuite. Un changement de visibilité est refusé, puisque Nav n'envoie pas `visibilitychange`.
- `navigator` arrive, avec son interface `Navigator`, de la même forme que dans Chrome.
- `navigator.userAgent` est exactement l'en-tête `User-Agent` que Nav envoie, et `appVersion` en découle comme dans Chrome.
- `navigator.onLine` dit vrai : faux pour une page ouverte hors ligne, vrai quand Nav peut atteindre le réseau.
- `cookieEnabled`, `webdriver`, `pdfViewerEnabled`, `doNotTrack` et `javaEnabled()` disent ce qu'est Nav : pas de cookies gardés, pas de WebDriver, pas de lecteur PDF, pas de `DNT`.
- `navigator.platform` vaut `"Win32"` sous Windows, comme Chrome.

### Toujours refusé
- `navigator.vendor`, `language` / `languages`, `userAgentData`, `hardwareConcurrency`, `deviceMemory`, presse-papiers, géolocalisation, `sendBeacon` et le reste de `Navigator`.
- `navigator.platform` hors de Windows.

### Chiffres
- 12 cas comparés à Chrome 156 (identiques octet pour octet), 34 refus vérifiés dans les deux interprètes.
- YouTube : 11 scripts en échec. Aucun ne bute plus sur `visibilityState` ni sur `navigator` ; deux vont plus loin, jusqu'à `userAgentData` et `CustomEvent`.

## 15 décembre 2026 (suite) — Les verrous de YouTube sautent

### Nouveautés
- Les chaînes JavaScript peuvent contenir des demi-paires isolées (`"\ud801"`), comme dans Chrome. Couper un emoji en deux puis recoller les moitiés redonne l'emoji.
- Les expressions régulières construites sur ces chaînes trouvent les mêmes correspondances que Chrome, avec ou sans `u`. La détection du sens d'écriture (arabe, hébreu) du script principal de YouTube passe.
- `encodeURI`, `encodeURIComponent`, `isWellFormed` et `toWellFormed` arrivent.
- `trustedTypes` : les pages créent leurs politiques et fabriquent du HTML, des scripts et des URL « de confiance », que `innerHTML` et `setAttribute` acceptent comme Chrome.
- Nav lit les en-têtes `Content-Security-Policy`. Sous une politique qui exige Trusted Types (celle de YouTube), une chaîne brute dans un puits est refusée proprement plutôt qu'acceptée en silence.
- `CustomEvent` : constructeur, `detail`, `initCustomEvent`, `document.createEvent('CustomEvent')`.
- `navigator.userAgentData` sur les pages sécurisées : il dit honnêtement « Nav », bureau, Windows. `getHighEntropyValues` répond ce que Nav sait vraiment. `window.isSecureContext` arrive.
- `IntersectionObserver` et `IntersectionObserverEntry` sont détectables, et leur constructeur vérifie ses options comme Chrome.
- `Blob` de texte et de blobs : `size`, `slice` et `text()` donnent les mêmes octets et le même texte que Chrome.
- `window.postMessage` vers la même fenêtre : les messages arrivent comme une tâche, dans l'ordre de Chrome parmi les minuteries.
- Les tableaux gelés du Web (`brands`, `thresholds`, `ports`) se lisent librement ; toute modification est refusée.

### Corrections
- Les écouteurs d'un événement envoyé à la fenêtre s'exécutent dans l'ordre d'ajout, comme Chrome (Nav appelait d'abord ceux de capture).
- Une page qui s'envoie des messages sans fin ne bloque plus le navigateur : arrêt sur une erreur de limite après 10 000 tâches au même instant.
- Un argument refusé en route vers le navigateur ne garde plus d'objets en vie jusqu'à la fin de la page.
- `JSON.stringify` compte son indentation en unités UTF-16, comme Chrome.
- Une ligne de la table `postMessage` dépendait de la vitesse de la machine dans Chrome ; elle ne compare plus que ce qui est stable.

### Performances
- L'interpréteur de référence est jusqu'à 10 % plus rapide (chemin court pour `+` et les comparaisons entre nombres). L'IR typé et le code natif sont inchangés (mesuré avant et après la fusion, 3 passes alternées).

### Toujours refusé
- Demi-paires isolées dans les clés de propriétés, `toUpperCase` / `toLowerCase`, `normalize`, `localeCompare`, et dans ce qui part vers le navigateur.
- Observer un élément avec `IntersectionObserver` (il faut que les scripts voient la mise en page).
- `Blob` binaire (`ArrayBuffer`, tableaux typés), `arrayBuffer()`, `stream()`.
- `postMessage` d'objets (clone structuré), transferts, autres fenêtres.
- `userAgentData` : version du système, architecture, format d'appareil.

### Chiffres
- 80 cas comparés à Chrome 156 (7 tables, recalculées par empreinte), 111 refus vérifiés.
- Chaînes : 800 cas et programmes comparés à Node, plus 16 000 programmes aléatoires sans écart, et 37 refus.
- `check.sh` : 686 tests passés.
- YouTube : 9 scripts en échec (11 avant). Le script principal passe les demi-paires et s'arrête désormais sur `BigInt64Array`.

## 15 décembre 2026 (soir) — On mesure le Web

### Nouveautés
- Nav mesure désormais ce qu'il sait faire sur un corpus fixe de 110 sites, mondiaux et français (`nav-corpus`, liste dans `corpus/sites.txt`).
- Pour chaque script d'une page, Nav dit s'il est allé au bout, et sinon pourquoi (`nav --script-report`).
- Le résumé compte d'abord les vraies pages, sans les murs anti-robots, les pages d'erreur et les pages minuscules.
- Un tableau « premier blocage » montre ce qui arrête chaque page en premier, donc ce qui en débloquera le plus.

### Trouvé grâce au corpus (à corriger)
- Trois bogues de l'analyseur qui rejettent du JavaScript valide : `in` dans une tête de `for`, des redéclarations légales, les commentaires `<!--` / `-->`.
- Environ un quart des sites bloque Nav à l'entrée (Cloudflare, DataDome…) à cause de son User-Agent inconnu.

### Chiffres
- Vraies pages : 83 sites sur 110. **49,8 % des scripts vont au bout** (19 % des octets). Le relevé, refait une seconde fois, donne le même résultat à 0,3 point près.
- Une seule page passe entièrement, et ce n'est probablement pas la vraie page.
- Premiers blocages : `currentScript` (8 pages), `document.cookie` (5), fonctions dans un bloc (5), modules (4), `localStorage` (4).
- Refus les plus répandus : trous dans les tableaux (27 sites), fonctions dans un bloc (22), `document.cookie` (19), tête de `for` (18), générateurs (18), `currentScript` (17 sites, 253 scripts).
- Un relevé prend un peu plus d'une minute ; il est daté dans `corpus/results/2026-12-15.md`.
