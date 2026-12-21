/*
 * Exo Browser darken-light-pages style remover.
 */
(function () {
  try {
    var existing = document.getElementById("__exo-darken__");
    if (existing && existing.parentNode) existing.parentNode.removeChild(existing);
  } catch (e) {
    /* never throw */
  }
})();