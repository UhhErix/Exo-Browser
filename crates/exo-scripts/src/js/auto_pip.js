/*
 * Exo Browser automatic Picture-in-Picture.
 * Floats the playing video when the browser puts the page away (window.__exoAutoPipLeave,
 * called with a user gesture), and brings it back when the page shows again. Installs once per top-level document.
 */
(function () {
  if (window.top !== window) return;

  try {
    if (window.__exoAutoPipInstalled) return;
    window.__exoAutoPipInstalled = true;

    var autoEntered = false;

    function findPlayingVideo() {
      var videos;
      try {
        videos = document.querySelectorAll("video");
      } catch (e) {
        return null;
      }
      var best = null;
      var bestArea = 0;
      for (var i = 0; i < videos.length; i++) {
        var video = videos[i];
        try {
          if (!video || video.paused || video.ended) continue;
          var rect = video.getBoundingClientRect();
          if (!rect || rect.width <= 0 || rect.height <= 0) continue;
          var viewW = window.innerWidth || document.documentElement.clientWidth || 0;
          var viewH = window.innerHeight || document.documentElement.clientHeight || 0;
          if (viewW > 0 && viewH > 0) {
            if (rect.right <= 0 || rect.bottom <= 0 || rect.left >= viewW || rect.top >= viewH) continue;
          }
          var cs = window.getComputedStyle ? window.getComputedStyle(video) : null;
          if (cs) {
            if (cs.display === "none" || cs.visibility === "hidden" || cs.visibility === "collapse") continue;
            if (parseFloat(cs.opacity) === 0) continue;
          }
          var duration = 0;
          try {
            duration = video.duration;
          } catch (e) {}
          if (typeof duration === "number" && isFinite(duration) && duration <= 0) continue;
          var area = rect.width * rect.height;
          if (area > bestArea) {
            bestArea = area;
            best = video;
          }
        } catch (e) {}
      }
      return best;
    }

    function exitAutoPip() {
      autoEntered = false;
      try {
        if (document.pictureInPictureElement && typeof document.exitPictureInPicture === "function") {
          var result = document.exitPictureInPicture();
          if (result && typeof result.catch === "function") result.catch(function () {});
        }
      } catch (e) {}
    }

    // Called by the browser as the page is put away, with a user gesture (pages may only
    // float a video in answer to the user). Floats the playing video, if any.
    window.__exoAutoPipLeave = function () {
      try {
        // The browser's setting: window.__exoAutoPip = false turns this off.
        if (window.__exoAutoPip === false) return;
        if (autoEntered || document.pictureInPictureElement) return;
        if (document.pictureInPictureEnabled === false) return;
        var video = findPlayingVideo();
        if (!video) return;
        try {
          video.removeAttribute("disablePictureInPicture");
        } catch (e) {}
        try {
          video.disablePictureInPicture = false;
        } catch (e) {}
        var request = video.requestPictureInPicture();
        if (request && typeof request.then === "function") {
          request.then(
            function () {
              autoEntered = true;
            },
            function () {
              autoEntered = false;
            }
          );
        }
      } catch (e) {}
    };

    // Coming back to the page brings an automatically floated video home.
    function onVisibilityChange() {
      try {
        if (autoEntered && !document.hidden && document.visibilityState === "visible") exitAutoPip();
      } catch (e) {}
    }

    document.addEventListener("visibilitychange", onVisibilityChange);
    document.addEventListener("leavepictureinpicture", function () {
      autoEntered = false;
    });
  } catch (e) {
    /* never throw */
  }
})();