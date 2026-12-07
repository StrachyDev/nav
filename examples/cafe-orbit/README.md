# Cafe Orbit - page de demonstration

Petit site fictif, sans JavaScript ni ressource distante, destine a exercer le
sous-ensemble actuellement supporte par Nav. Il sert de complement a
`examples/demo.html` : plus dense, avec des images locales et plusieurs
feuilles de style.

```sh
./target/release/nav examples/cafe-orbit/index.html --out /tmp/cafe-orbit.ppm
./target/release/nav-viewer examples/cafe-orbit/index.html
```

## Ce que la page exerce

- HTML5 : en-tetes, sections, articles, liens, listes de texte inline ;
- deux feuilles externes locales (`theme.css`, `layout.css`) et une feuille
  `<style>` inline ;
- `:root`, proprietes personnalisees `--x`, `var(--x)` et repli `var(--x, ...)` ;
- cascade : `.accent` en `!important` contre un `style="color: ..."` inline ;
- selecteurs de classe, de type, descendant, attribut (`[data-kind="..."]`),
  `:first-child`, `:last-child`, `:nth-child(odd|2)`, `:not(.plain)` et
  `:empty` ;
- boites bloc et inline, largeurs en pixels et pourcentages, `box-sizing`,
  marges, remplissages, bordures `solid` ;
- `text-align`, `white-space: nowrap` et `overflow: hidden` sur le bandeau
  defilant ;
- `vertical-align` sur le logo, la navigation et l'avatar ;
- `sup` et `sub` dans les statistiques et le texte ;
- images locales PNG : logo et avatar avec transparence, grandes images
  remplacées, vignettes de cartes mises a l'echelle ;
- couleurs nommees, hexadecimales et `rgba()` avec alpha.

Le texte visible est volontairement en ASCII : la police bitmap actuelle ne
dessine que les caracteres ASCII imprimables. Les images sont des fixtures
generees, sans dependance a un service externe.
