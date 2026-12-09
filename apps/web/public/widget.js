/*
 * Dhabok chat box loader. Put this on your website:
 *
 *   <script src="https://YOUR-DHABOK-SITE/widget.js" data-key="YOUR-KEY" async></script>
 *
 * It adds a round button; the chat opens in a frame served by Dhabok, so
 * your page never sees the conversation and the chat never sees your page.
 * Optional: data-label="Chat with us", data-color="#234E70",
 * data-position="left".
 */
(function () {
  "use strict";
  var script = document.currentScript;
  if (!script || window.__dhabokChat) return;
  var key = script.getAttribute("data-key") || "";
  if (!/^[A-Za-z0-9_-]{20,64}$/.test(key)) return;
  window.__dhabokChat = true;
  var origin = new URL(script.src).origin;
  var label = script.getAttribute("data-label") || "Chat";
  var color = script.getAttribute("data-color") || "#234E70";
  if (!/^#[0-9a-fA-F]{6}$/.test(color)) color = "#234E70";
  var side = script.getAttribute("data-position") === "left" ? "left" : "right";

  var button = document.createElement("button");
  button.type = "button";
  button.setAttribute("aria-label", label);
  button.setAttribute("aria-expanded", "false");
  button.textContent = "💬";
  button.style.cssText =
    "position:fixed;bottom:20px;" +
    side +
    ":20px;width:56px;height:56px;border-radius:50%;" +
    "border:0;cursor:pointer;font-size:24px;line-height:56px;color:#fff;z-index:2147483646;" +
    "box-shadow:0 4px 14px rgba(0,0,0,.25);background:" +
    color;

  var frame = null;
  function toggle() {
    if (!frame) {
      frame = document.createElement("iframe");
      frame.src =
        origin + "/embed/chat/" + key + "?page=" + encodeURIComponent(location.href.slice(0, 400));
      frame.title = label;
      frame.setAttribute("allow", "clipboard-write");
      frame.style.cssText =
        "position:fixed;bottom:88px;" +
        side +
        ":20px;width:min(380px,calc(100vw - 40px));" +
        "height:min(560px,calc(100vh - 120px));border:0;border-radius:14px;background:#fff;" +
        "box-shadow:0 8px 30px rgba(0,0,0,.25);z-index:2147483647;display:none";
      document.body.appendChild(frame);
    }
    var open = frame.style.display === "none";
    frame.style.display = open ? "block" : "none";
    button.setAttribute("aria-expanded", open ? "true" : "false");
    button.textContent = open ? "✕" : "💬";
  }
  button.addEventListener("click", toggle);
  function mount() {
    document.body.appendChild(button);
  }
  if (document.body) mount();
  else document.addEventListener("DOMContentLoaded", mount);
})();
