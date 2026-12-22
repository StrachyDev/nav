## Définition de “fin” (pragmatique)

Fondation de rendu **spec-driven + centralisée** (règles au bon étage, pas de logique dispersée), avec cas réduits/TDD, suffisante pour que `https://fr.wikipedia.org/wiki/Rust_(langage)` soit **structurellement fidèle** à la référence Firefox (pas de bugs majeurs de layout/paint), hors moteur navigateur complet.

## Progression globale estimée

**~45 %** (base saine posée ; les chantiers de modèle restent importants).

## Liste à faire (priorisée)

| Priorité | Chantier | État | Avancement | Détail / critère de fin |
|---|---|---:|---:|---|
| P0 | **BFC / formatting-context unifié** | fait | 100% | `LayoutBox::establishes_block_formatting_context()` = source unique (layout + paint + margin-collapse). Commit `c1fbd36`. |
| P0 | **Replaced sizing centralisé (audit complet)** | en cours | 92% | Un seul calcul used-size (`intrinsic + specified + min/max + ratio + containing block`) utilisé par *tous* les chemins (inline/block/flex/grid/mesure intrinsèque). Flex/grid/abspos verrouillés par oracles Firefox (dont min/max precedence, max-width+max-height). Limite explicite: % height replaced non résolu sans modèle de containing-block height *défini* (test ignoré, TODO P0). Manque: audit call sites restants + cas abspos shrink-to-fit. |
| P0 | **Modèle containing block / résolution % centralisé** | en cours | 78% | Oracles Firefox ajoutés (K/L/M/N/O/P/Q/R/S). Confirmé OK: padding %, margin %, auto-width block, replaced abspos auto-size ne s’étire pas sur insets opposés (O/P), % height = auto quand CB height indéfinie (R). Fait: `ContainingBlock {x,y,width,height,height_definite}` plumbé (block/replaced/abspos/inline-flow), % height résolu quand CB height définie (normal block + replaced), abspos % left/top/right/bottom/width/height résolus contre padding box ancêtre positionné (L/S), initial containing block (viewport) porte une hauteur définie pour `% height` root/body. Reste: propager definiteness dans plus de chemins (flex/grid/table/inline-block) + audit call sites restants + autres cas viewport/root spéciaux si besoin. |
| P0 | **Bug géométrie Wikipedia (1126px)** | en cours | 50% | Reproduit local (`examples/rust.html`, 1126px). Cause initiale “infobox contenue par BFC section” invalidée. Fixé: grid row sizing — un item qui span des rows min-content + 1fr n’inflate plus les rows min-content (`grid_spanning_item_does_not_inflate_min_content_sibling_rows`), ce qui retire ~334px de décalage (toolbar row). État pinned (`clientpref-1`): `Histoire` y=1112.65, contenu 794px. Oracle Firefox (y=206.4, `#mwgg` w=944) correspond à appearance unpinned (`clientpref-0`); en unpinned, `columnEnd` est vide (`x=1082 w=0`) mais la 1re colonne `mw-body` reste 818px au lieu de ~948px (`minmax(0,59.25rem) min-content`) => `Histoire` y=1034.65. Prochain fix TDD: sizing grid minmax + 2e colonne min-content vide. |
| P1 | **Paint phases (CSS2.1 Appendix E)** | à faire | 25% | Remplacer l’approximation subtree-atomique par phases explicites (bg/border block, floats, inline/replaced, positioned). Fermer le TODO “inline text over float in same block”. |
| P1 | **Tables (step 5, modèle d’abord)** | en cours | 30% | Fait: base + `%` cell width + parse `border-collapse`. Reste: `border-collapse` layout/paint, `border-spacing`, anonymous table boxes, baseline vertical-align (TDD par cas). |
| P1 | **Layout inline/block – cas restants** | en cours | 55% | Fait: floats/wrap/clear/BFC/margin-collapse de base/nowrap/br. Reste: margin-collapse cas limites, interactions float/inline/blocs, hauteurs %/auto edge cases. |
| P1 | **Positioned/stacking** | à faire | 20% | z-index/positioned descendants, stacking contexts (opacity/transform etc.), ordre paint conforme. |
| P2 | **Ressources/réseau (fondation perf/robustesse)** | en cours | 50% | Fait: fetch images CSS utilisées + retry borné/concurrence. Reste: tests/contrats (URL protocol-relative, retry transient uniquement) + cache/politique explicite. |
| P2 | **Couverture spec/TDD & audit** | en cours | 60% | `docs/spec-foundation.md` + `docs/tdd-matrix.md` + tests séparés en place. Reste: fermer les TODO matrice, audits cascade/layout/paint/replaced, garder les cas réduits nommés par règle spec. |

## Ordre d’exécution recommandé (le plus “fondation”, faible dispersion)

1. **P0 replaced sizing audit/centralisation** (finir l’invariant “un seul calcul”).  
2. **P0 containing block / résolution %** (modèle explicite).  
3. **P0 cas réduit géométrie Wikipedia 1126px** (valide le modèle sur la cible).  
4. **P1 paint phases Appendix E** ou **P1 tables step 5** (selon la prochaine fidélité visible visée).  
5. Continuer en boucle **règle spec → cas réduit → test → fix → matrice**.
