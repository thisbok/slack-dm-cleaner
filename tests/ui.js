// 실제 앱 창에서 전체 흐름을 확인한다: DEMO_SCRIPT=tests/ui.js cargo run --features demo
// 가짜 Slack에 연결하며, 끝나면 앱이 결과를 종료 코드로 알리고 종료한다.
window.addEventListener("load", async () => {
  const log = text => fetch("/api/log", { method: "POST", body: String(text) });
  const fail = async text => { await log("FAIL: " + text); throw new Error(text); };
  window.onerror = (m, f, line) => { fail(`${m} (${line})`); };
  document.addEventListener("securitypolicyviolation", e => fail(`CSP ${e.blockedURI} ${e.violatedDirective}`));
  const until = async (ready, what) => {
    for (let i = 0; i < 150; i++) { if (ready()) return; await new Promise(r => setTimeout(r, 60)); }
    await fail("never: " + what);
  };
  const same = async (actual, wanted) => { if (actual !== wanted) await fail(`got "${actual}", wanted "${wanted}"`); };
  const type = (id, v) => { $(id).value = v; $(id).dispatchEvent(new Event("input")); $(id).dispatchEvent(new Event("change")); };
  const texts = () => {
    const out = [], w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    while (w.nextNode()) if (!w.currentNode.parentElement.closest("script, pre, #lang")) out.push(w.currentNode.data);
    for (const e of document.querySelectorAll("[placeholder], [aria-label]")) out.push(e.placeholder || e.ariaLabel);
    return out.map(x => x.trim()).filter(Boolean);
  };
  const korean = /[가-힣]/;

  await until(() => $("settings").open || dms.length, "start");
  if (LANG.code === "ko") {  // 2단계: 언어를 바꿔 새로 열린 화면
    await until(() => $("settings").open, "settings in Korean");
    const known = ["SlackDMCleaner", "1:1 DM"], left = texts().filter(x => !korean.test(x) && !known.includes(x));
    if (left.length) await fail("not translated: " + left.join(" | "));
    return log("DONE");
  }

  await same($("setDel").disabled, true);
  type("token", "xoxp-bad"); $("setCheck").click(); await until(() => $("setState").className === "bad", "bad key");
  type("token", "xoxp-good"); $("setSave").click(); await until(() => dms.length === 3, "conversations");
  await same($("who").textContent, "Connected as me @ Demo");
  $("setClose").click(); await log("key ok");

  $("dmAll").click(); $("scan").click(); await until(() => !running && groups.length === 2, "search");
  await same($("summary").textContent, "4 messages of yours in 2 conversations (all time)");
  await same(document.title, "SlackDMCleaner");  // 메시지 안의 HTML이 실행되지 않음
  const listed = () => $("dms").querySelectorAll("label").length;
  await same(`${listed()} ${$("hiddenCount").textContent} ${chosen.size}`, "2 1 hidden 2");  // 0개인 대화는 숨기고 선택도 푼다
  $("hideEmpty").click(); await same(listed(), 3); $("hideEmpty").click(); await same(listed(), 2);
  const zero = Object.values(counts).find(c => c.n === 0);
  zero.before = "2026-01-01"; drawDms(); await same(listed(), 3); zero.before = null; drawDms();  // 일부 기간만 조회했으면 보여준다
  type("msgSearch", "reply"); $("pickNone").click(); type("msgSearch", "");
  $("del").click(); type("cInput", "2"); await same($("cYes").disabled, true); type("cInput", "3"); $("cYes").click();
  await until(() => !running && $("notice").textContent, "delete");
  await same($("notice").textContent, "3 messages deleted."); await log("search and delete ok");

  $("openAuto").click(); await until(() => $("auto").open, "auto-delete dialog");
  type("autoBy", "range"); type("autoBefore", "2026-06-30"); type("autoDay", "once"); type("autoDate", "2999-01-05");
  await same($("autoSave").disabled, true); $("autoAgree").click(); $("autoSave").click();
  await until(() => auto.schedule, "save schedule");
  if (!$("autoState").textContent.startsWith("Auto-delete is on, once")) await fail($("autoState").textContent);
  const mixed = texts().filter(x => korean.test(x)); if (mixed.length) await fail("Korean in English: " + mixed.join(" | "));
  $("autoOff").click(); await until(() => !auto.schedule, "turn off"); $("autoClose").click(); await log("schedule ok");

  $("openSet").click(); $("setDel").click(); await same(saved, true); $("setDel").click(); await until(() => !saved, "delete key");
  await log("delete key ok"); type("lang", "ko");
});
