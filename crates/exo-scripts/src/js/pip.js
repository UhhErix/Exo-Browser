/*
 * Exo Browser floating video toggle.
 * Picks the most relevant video and enters or exits Picture-in-Picture.
 */
(function () {
  function post(ok, reason) {
    try {
      var chrome = window.chrome;
      if (chrome && chrome.webview && typeof chrome.webview.postMessage === "function") {
        chrome.webview.postMessage(JSON.stringify({ type: "exo-pip", ok: !!ok, reason: String(reason || "") }));
      }
    } catch (e) {
      /* never throw */
    }
  }

  function isVisible(el) {
    try {
      if (!el) return false;
      var rect = el.getBoundingClientRect();
      if (!rect || rect.width <= 0 || rect.height <= 0) return false;
      var viewW = window.innerWidth || document.documentElement.clientWidth || 0;
      var viewH = window.innerHeight || document.documentElement.clientHeight || 0;
      if (viewW > 0 && viewH > 0) {
        if (rect.right <= 0 || rect.bottom <= 0 || rect.left >= viewW || rect.top >= viewH) return false;
      }
      var cs = window.getComputedStyle ? window.getComputedStyle(el) : null;
      if (cs) {
        if (cs.display === "none" || cs.visibility === "hidden" || cs.visibility === "collapse") return false;
        if (parseFloat(cs.opacity) === 0) return false;
      }
      return true;
    } catch (e) {
      return false;
    }
  }

  function area(el) {
    try {
      var rect = el.getBoundingClientRect();
      return rect.width * rect.height;
    } catch (e) {
      return 0;
    }
  }

  function isPlaying(video) {
    try {
      return !video.paused && !video.ended && video.readyState >= 2;
    } catch (e) {
      return false;
    }
  }

  function pickVideo() {
    var videos = [];
    try {
      videos = Array.prototype.slice.call(document.querySelectorAll("video"));
    } catch (e) {
      videos = [];
    }
    if (!videos.length) return null;

    var playing = [];
    var i;
    for (i = 0; i < videos.length; i++) {
      if (isPlaying(videos[i]) && isVisible(videos[i])) playing.push(videos[i]);
    }
    if (playing.length) {
      playing.sort(function (a, b) {
        var av = a.muted ? 0 : 1;
        var bv = b.muted ? 0 : 1;
        if (av !== bv) return bv - av;
        return area(b) - area(a);
      });
      return playing[0];
    }

    var candidates = [];
    for (i = 0; i < videos.length; i++) {
      var video = videos[i];
      var duration = 0;
      try {
        duration = video.duration;
      } catch (e) {}
      if (typeof duration === "number" && isFinite(duration) && duration > 0 && isVisible(video)) {
        candidates.push(video);
      }
    }
    candidates.sort(function (a, b) {
      return area(b) - area(a);
    });
    return candidates.length ? candidates[0] : null;
  }

  (async function () {
    try {
      var current = document.pictureInPictureElement;
      if (current) {
        try {
          await document.exitPictureInPicture();
          post(true, "exited");
        } catch (e) {
          post(false, (e && e.name) ? String(e.name) : "exit-failed");
        }
        return;
      }

      if (document.pictureInPictureEnabled === false) {
        post(false, "not-supported");
        return;
      }

      var video = pickVideo();
      if (!video) {
        post(false, "no-video");
        return;
      }

      try {
        video.removeAttribute("disablePictureInPicture");
      } catch (e) {}
      try {
        video.disablePictureInPicture = false;
      } catch (e) {}

      try {
        await video.requestPictureInPicture();
        post(true, "entered");
      } catch (e) {
        post(false, (e && e.name) ? String(e.name) : "request-failed");
      }
    } catch (e) {
      post(false, "error");
    }
  })();
})();