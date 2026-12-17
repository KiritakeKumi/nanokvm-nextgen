import { chromium } from "playwright-core";
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";

const browser = await chromium.launch({ channel: "chrome", headless: true });
try {
  const page = await browser.newPage();
  page.on("pageerror", err => console.error(err.message));
  const url = "http://127.0.0.1:8080";
  const denied = await page.request.post(url + "/api/webrtc/offer", {data: {offer_sdp: ""}});
  assert.equal(denied.status(), 401);
  await page.goto(url);
  const field = page.locator("#kvm-password");
  await field.fill(readFileSync("config/initial-password", "utf8").trim());
  const answer = page.waitForResponse(r => r.url().endsWith("/api/webrtc/offer"));
  await field.press("Enter");
  const response = await answer;
  assert.equal(response.status(), 200);
  assert.match((await response.json()).answer_sdp, /H264\/90000/i);
  await page.waitForFunction(() => [...document.querySelectorAll("video")].some(v =>
    v.srcObject instanceof MediaStream && v.videoWidth === 1920 && v.videoHeight === 1080 &&
    v.getVideoPlaybackQuality().totalVideoFrames >= 8 && v.currentTime > 0 &&
    v.checkVisibility({opacityProperty:true, visibilityProperty:true})));
  console.log("LeafKVM login, WebRTC negotiation and 1080p H.264 playback passed");
} finally {
  await browser.close();
}
