/* Offline native display adapter. Runtime bytes, data and rendering remain canonical. */
(function () {
  "use strict";
  var boot = window.__talosBallConfiguration || {};
  var metricsEnabled = boot.metricsEnabled === true;
  var testMode = boot.testing === true;
  var now = window.__talosBallTestWallNow || performance.now.bind(performance);
  var state = { visible: false, reduced: false, active: false, destroyed: false };
  var frames = 0, totalCallbackMs = 0, maximumCallbackMs = 0;
  var activeElapsedMs = 0, activeStartedAt = null;
  var pending = new Set();
  var engine = null;
  if (metricsEnabled) {
    var nativeRAF = window.requestAnimationFrame.bind(window);
    var nativeCancelRAF = window.cancelAnimationFrame.bind(window);
    window.requestAnimationFrame = function (callback) {
      var id = nativeRAF(function (timestamp) {
        pending.delete(id);
        var started = now();
        try { callback(timestamp); }
        finally {
          frames += 1;
          var duration = Math.max(0, now() - started);
          totalCallbackMs += duration;
          maximumCallbackMs = Math.max(maximumCallbackMs, duration);
        }
      });
      pending.add(id);
      return id;
    };
    window.cancelAnimationFrame = function (id) {
      pending.delete(id);
      nativeCancelRAF(id);
    };
  }
  function markActive(active) {
    if (active === state.active) return;
    if (activeStartedAt !== null) activeElapsedMs += Math.max(0, now() - activeStartedAt);
    activeStartedAt = active ? now() : null;
    state.active = active;
  }
  function setPresentation(visible, reduced) {
    if (state.destroyed || !engine) return false;
    visible = visible === true;
    reduced = reduced === true;
    var wasReduced = state.reduced;
    var wasVisible = state.visible;
    state.visible = visible;
    state.reduced = reduced;
    var active = visible && !reduced && !document.hidden;
    engine.setActive(active);
    markActive(active);
    if (reduced && (!wasReduced || visible !== wasVisible)) engine.renderStatic();
    return true;
  }
  function destroy() {
    if (state.destroyed) return;
    state.destroyed = true;
    state.visible = false;
    markActive(false);
    if (engine) { engine.destroy(); engine = null; }
  }
  function stats() {
    var elapsed = activeElapsedMs + (activeStartedAt === null ? 0 : Math.max(0, now() - activeStartedAt));
    return {
      instrumented: metricsEnabled, frames: frames, active: state.active,
      visible: state.visible && !document.hidden, reduced: state.reduced, destroyed: state.destroyed,
      rafPending: pending.size,
      fps: elapsed > 0 ? frames * 1000 / elapsed : 0,
      callbackMeanMs: frames > 0 ? totalCallbackMs / frames : 0,
      callbackMaxMs: maximumCallbackMs,
      emotionID: engine ? engine.emotionId : null
    };
  }
  // These calls preserve the approved default 02/blob/full/idle/RAF contract.
  var initialEmotion = typeof boot.emotion === "string" && boot.emotion ? boot.emotion : "02";
  engine = window.TalosBallRuntime.create(document.getElementById("talos-ball-host"), {
    emotion: initialEmotion, shape: "blob", idle: true, autostart: true, lite: false,
    label: "TalosBall"
  });
  function setEmotion(id) {
    if (state.destroyed || !engine || typeof id !== "string" || !id) return false;
    return !!engine.setEmotion(id);
  }
  var api = { setPresentation: setPresentation, setEmotion: setEmotion, destroy: destroy, stats: stats };
  if (testMode) {
    api.inspect = function () {
      return engine ? { spin: !!engine._spin, bounce: engine._bounceAt >= 0, bodyY: engine._lastPose ? engine._lastPose.body.y : 0 } : null;
    };
    api.snapshot = function () {
      var svg = document.querySelector("#talos-ball-host svg");
      return svg ? svg.outerHTML : "";
    };
  }
  window.__talosBallHost = Object.freeze(api);
  setPresentation(boot.visible === true, boot.reduced === true);
  document.addEventListener("visibilitychange", function () {
    // Document visibility is an additional constraint. It never overwrites the
    // native window/ancestor decision, so neither owner can resume the other.
    setPresentation(state.visible, state.reduced);
  });
  window.addEventListener("pagehide", destroy, { once: true });
})();
