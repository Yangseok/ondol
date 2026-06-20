/* AI 글쓰기 보조 공용 위젯 (D-064). /ai/assist를 호출해 textarea·Toast 에디터를 돕는다.
   페이지에 <meta name="csrf-token">가 있어야 한다. 버튼은 data-ai-* 속성으로 선언적으로 연결. */
(function () {
  function csrf() {
    var m = document.querySelector('meta[name="csrf-token"]');
    return m ? m.content : "";
  }
  async function call(task, context, instruction) {
    var body = new URLSearchParams({
      csrf_token: csrf(), task: task, context: context || "", instruction: instruction || ""
    });
    var res = await fetch("/ai/assist", {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: body
    });
    var data = {};
    try { data = await res.json(); } catch (e) {}
    if (!res.ok) throw new Error(data.error || ("요청 실패(" + res.status + ")"));
    return data.text || "";
  }

  function setStatus(bar, msg) {
    var s = bar.querySelector(".ai-status");
    if (s) s.textContent = msg || "";
  }

  // 대상에서 현재 텍스트 읽기/쓰기 — textarea 또는 Toast 에디터(window[editorVar]) 지원.
  function accessor(bar) {
    var ed = bar.dataset.aiEditor;       // 전역 에디터 변수명(Toast)
    var sel = bar.dataset.aiTarget;      // textarea/input 선택자
    if (ed && window[ed] && window[ed].getMarkdown) {
      var e = window[ed];
      return {
        get: function () { return e.getMarkdown(); },
        set: function (t) { e.setMarkdown(t); },
        append: function (t) { e.setMarkdown((e.getMarkdown() + "\n\n" + t).trim()); }
      };
    }
    var el = document.querySelector(sel);
    return {
      get: function () { return el ? el.value : ""; },
      set: function (t) { if (el) el.value = t; },
      append: function (t) { if (el) el.value = (el.value + "\n\n" + t).trim(); }
    };
  }

  async function run(bar, btn) {
    var task = btn.dataset.aiTask;
    var acc = accessor(bar);
    var cur = (acc.get() || "").trim();
    // draft는 본문 대신 지시/제목 사용
    var titleSel = bar.dataset.aiTitle;
    var titleEl = titleSel ? document.querySelector(titleSel) : null;
    var instruction = "";
    var context = cur;
    if (task === "draft") {
      instruction = (titleEl && titleEl.value.trim()) || cur;
      context = "";
      if (!instruction) { setStatus(bar, "제목 또는 내용을 입력하세요"); return; }
    } else if (!cur) {
      setStatus(bar, "먼저 내용을 입력하세요"); return;
    }
    btn.disabled = true; setStatus(bar, "생성 중…");
    try {
      var out = await call(task, context, instruction);
      if (task === "title") {
        // 제목 후보 — 첫 줄을 제목칸에 채우고 전체는 안내
        if (titleEl) titleEl.value = out.split("\n")[0].replace(/^[-*\d.\s]+/, "").trim();
        setStatus(bar, "제목 후보: " + out.replace(/\n/g, " · "));
      } else if (task === "summarize") {
        // 한 줄 소개/요약 대상이 따로면 거기에, 아니면 본문 교체 확인
        var sumSel = bar.dataset.aiSummary;
        var sumEl = sumSel ? document.querySelector(sumSel) : null;
        if (sumEl) { sumEl.value = out; setStatus(bar, "완료"); }
        else if (confirm("요약 결과로 본문을 바꿀까요?")) { acc.set(out); setStatus(bar, "완료"); }
        else setStatus(bar, "취소");
      } else if (task === "proofread") {
        if (confirm("다듬은 결과로 본문을 바꿀까요?")) { acc.set(out); setStatus(bar, "완료"); }
        else setStatus(bar, "취소");
      } else {
        // draft/expand/synthesize 등 — 본문 끝에 추가
        acc.append(out); setStatus(bar, "완료 — 본문에 추가됨");
      }
    } catch (e) {
      setStatus(bar, e.message);
    }
    btn.disabled = false;
  }

  function init() {
    document.querySelectorAll(".ai-bar").forEach(function (bar) {
      bar.querySelectorAll("[data-ai-task]").forEach(function (btn) {
        btn.addEventListener("click", function () { run(bar, btn); });
      });
    });
  }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", init);
  else init();
})();
