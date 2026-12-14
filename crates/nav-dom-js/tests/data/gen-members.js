// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Generates tests/data/members.tsv: the members of the interfaces Nav
// stands in for with one class, run by a browser, Chromium: run this
// file's text in the console of a page served over HTTP. Each line is a
// name, a tab, and the own property names of the prototypes it covers,
// `constructor` aside: `SVGElement`'s own, those of every SVG element's
// interface below `SVGElement` (for the tags below), `MathMLElement`'s, and
// those of `MouseEvent` and `UIEvent`. tests/dom.rs checks that Nav has
// each of them on the matching objects, provided or refused.
(() => {
  const SVG = "http://www.w3.org/2000/svg";
  const tags = ["a", "animate", "animateMotion", "animateTransform", "circle", "clipPath", "defs", "desc", "discard", "ellipse", "feBlend", "feColorMatrix", "feComponentTransfer", "feComposite", "feConvolveMatrix", "feDiffuseLighting", "feDisplacementMap", "feDistantLight", "feDropShadow", "feFlood", "feFuncA", "feFuncB", "feFuncG", "feFuncR", "feGaussianBlur", "feImage", "feMerge", "feMergeNode", "feMorphology", "feOffset", "fePointLight", "feSpecularLighting", "feSpotLight", "feTile", "feTurbulence", "filter", "foreignObject", "g", "image", "line", "linearGradient", "marker", "mask", "metadata", "mpath", "path", "pattern", "polygon", "polyline", "radialGradient", "rect", "script", "set", "stop", "style", "svg", "switch", "symbol", "text", "textPath", "title", "tspan", "use", "view"];
  const own = (prototype) => Object.getOwnPropertyNames(prototype).filter((name) => name !== "constructor");
  const below = new Set();
  for (const tag of tags) {
    for (let p = Object.getPrototypeOf(document.createElementNS(SVG, tag)); p !== SVGElement.prototype; p = Object.getPrototypeOf(p)) {
      for (const name of own(p)) below.add(name);
    }
  }
  return [
    ["SVGElement", own(SVGElement.prototype)],
    ["SVGElement subclasses", [...below].sort()],
    ["MathMLElement", own(MathMLElement.prototype)],
    ["MouseEvent", own(MouseEvent.prototype)],
    ["UIEvent", own(UIEvent.prototype)],
  ].map(([name, members]) => name + "\t" + members.join(" ")).join("\n") + "\n";
})()
