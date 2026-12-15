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
