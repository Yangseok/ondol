/* AI 글쓰기 보조 — 드래그 이동 가능한 레이어 팝업 (D-064).
   각 에디터 위의 .ai-bar(data-ai-* 설정 보관)의 "AI 글쓰기" 버튼을 누르면 공용 팝업이 뜬다.
   자유 프롬프트를 입력해 /ai/assist를 호출하고, 결과를 본문/제목/한 줄 소개에 적용한다.
   페이지에 <meta name="csrf-token">가 있어야 한다. */
(function () {
  // i18n (D-093): 서버(base.html)가 window.ONDOL_I18N으로 번역을 주입한다. 없으면 한국어 폴백.
  var L = window.ONDOL_I18N || {};
  function tr(k, fb) { return L[k] || fb; }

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
    if (!res.ok) throw new Error(data.error || (tr("req_fail","요청 실패(") + res.status + ")"));
    return data.text || "";
  }

  // 대상 읽기/쓰기 — textarea 또는 Toast 에디터(window[editorVar]) 지원.
  function accessor(bar) {
    var ed = bar.dataset.aiEditor;   // 전역 에디터 변수명(Toast)
    var sel = bar.dataset.aiTarget;  // textarea/input 선택자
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

  // 프롬프트 입력을 거드는 빠른 예시(클릭하면 입력란에 채워짐).
  var PRESETS = [
    { label: tr("p_draft","초안"), text: tr("p_draft_t","다음 주제로 글을 작성해줘: "), ctx: false },
    { label: tr("p_continue","이어쓰기"), text: tr("p_continue_t","현재 본문을 자연스럽게 이어서 더 써줘."), ctx: true },
    { label: tr("p_polish","다듬기"), text: tr("p_polish_t","현재 본문의 맞춤법과 어색한 문장을 자연스럽게 다듬어줘."), ctx: true },
    { label: tr("p_summary","요약"), text: tr("p_summary_t","현재 본문을 핵심만 간결하게 요약해줘."), ctx: true },
    { label: tr("p_titles","제목 추천"), text: tr("p_titles_t","현재 본문에 어울리는 제목 후보 5개를 한 줄에 하나씩 제안해줘."), ctx: true }
  ];

  var modal, current; // current = { bar, acc, titleEl, summaryEl }

  function buildModal() {
    modal = document.createElement("div");
    modal.className = "ai-modal";
    modal.hidden = true;
    modal.innerHTML =
      '<div class="ai-modal-head">' +
        '<span class="ai-modal-title">' + tr("modal_title","✨ AI 글쓰기") + '</span>' +
        '<button type="button" class="ai-modal-close" aria-label="' + tr("close","닫기") + '">✕</button>' +
      '</div>' +
      '<div class="ai-modal-body">' +
        '<div class="ai-presets"></div>' +
        '<textarea class="ai-prompt" rows="3" placeholder="' + tr("prompt_ph","") + '"></textarea>' +
        '<label class="ai-ctx"><input type="checkbox" class="ai-use-ctx"> ' + tr("use_ctx","현재 본문 참고") + '</label>' +
        '<div class="ai-gen-row">' +
          '<button type="button" class="btn btn-primary btn-sm ai-gen">' + tr("generate","생성") + '</button>' +
          '<span class="ai-msg"></span>' +
        '</div>' +
        '<textarea class="ai-result" rows="6" placeholder="' + tr("result_ph","") + '"></textarea>' +
        '<div class="ai-apply" hidden>' +
          '<button type="button" class="btn btn-sm" data-apply="append">' + tr("insert","본문에 삽입") + '</button>' +
          '<button type="button" class="btn btn-sm" data-apply="set">' + tr("replace","본문 바꾸기") + '</button>' +
          '<button type="button" class="btn btn-sm ai-apply-title" data-apply="title">' + tr("to_title","제목에 넣기") + '</button>' +
          '<button type="button" class="btn btn-sm ai-apply-summary" data-apply="summary">' + tr("to_summary","한 줄 소개에") + '</button>' +
          '<button type="button" class="btn btn-sm" data-apply="copy">' + tr("copy","복사") + '</button>' +
        '</div>' +
      '</div>';
    document.body.appendChild(modal);

    // 프리셋 칩
    var presetBox = modal.querySelector(".ai-presets");
    PRESETS.forEach(function (p) {
      var b = document.createElement("button");
      b.type = "button";
      b.className = "ai-preset";
      b.textContent = p.label;
      b.addEventListener("click", function () {
        var pr = modal.querySelector(".ai-prompt");
        pr.value = p.text;
        modal.querySelector(".ai-use-ctx").checked = !!p.ctx;
        pr.focus();
        if (!p.ctx) pr.setSelectionRange(pr.value.length, pr.value.length);
      });
      presetBox.appendChild(b);
    });

    modal.querySelector(".ai-modal-close").addEventListener("click", close);
    modal.querySelector(".ai-gen").addEventListener("click", generate);
    modal.querySelectorAll("[data-apply]").forEach(function (b) {
      b.addEventListener("click", function () { apply(b.dataset.apply); });
    });
    makeDraggable(modal, modal.querySelector(".ai-modal-head"));
    document.addEventListener("keydown", function (e) {
      if (e.key === "Escape" && !modal.hidden) close();
    });
  }

  function makeDraggable(box, handle) {
    var sx, sy, ox, oy, dragging = false;
    handle.addEventListener("mousedown", function (e) {
      if (e.target.classList.contains("ai-modal-close")) return;
      dragging = true;
      var r = box.getBoundingClientRect();
      box.style.left = r.left + "px";
      box.style.top = r.top + "px";
      box.style.transform = "none";
      sx = e.clientX; sy = e.clientY; ox = r.left; oy = r.top;
      e.preventDefault();
    });
    document.addEventListener("mousemove", function (e) {
      if (!dragging) return;
      var nx = Math.max(0, Math.min(window.innerWidth - 80, ox + e.clientX - sx));
      var ny = Math.max(0, Math.min(window.innerHeight - 40, oy + e.clientY - sy));
      box.style.left = nx + "px";
      box.style.top = ny + "px";
    });
    document.addEventListener("mouseup", function () { dragging = false; });
  }

  function open(bar) {
    if (!modal) buildModal();
    current = {
      bar: bar,
      acc: accessor(bar),
      titleEl: bar.dataset.aiTitle ? document.querySelector(bar.dataset.aiTitle) : null,
      summaryEl: bar.dataset.aiSummary ? document.querySelector(bar.dataset.aiSummary) : null
    };
    // 제목/한 줄 소개 적용 버튼은 대상이 있을 때만
    modal.querySelector(".ai-apply-title").hidden = !current.titleEl;
    modal.querySelector(".ai-apply-summary").hidden = !current.summaryEl;
    modal.querySelector(".ai-result").value = "";
    modal.querySelector(".ai-apply").hidden = true;
    modal.querySelector(".ai-msg").textContent = "";
    // 중앙 정렬로 초기화
    modal.style.left = ""; modal.style.top = ""; modal.style.transform = "";
    modal.hidden = false;
    modal.querySelector(".ai-prompt").focus();
  }

  function close() { if (modal) modal.hidden = true; }

  async function generate() {
    var promptEl = modal.querySelector(".ai-prompt");
    var instruction = promptEl.value.trim();
    if (!instruction) { msg(tr("enter_prompt","요청을 입력하세요")); promptEl.focus(); return; }
    var context = modal.querySelector(".ai-use-ctx").checked ? (current.acc.get() || "").trim() : "";
    var btn = modal.querySelector(".ai-gen");
    btn.disabled = true; msg(tr("generating","생성 중…"));
    try {
      var out = await call("prompt", context, instruction);
      var rs = modal.querySelector(".ai-result");
      rs.value = out;
      modal.querySelector(".ai-apply").hidden = false;
      msg(tr("done","완료 — 결과를 확인하고 적용하세요"));
    } catch (e) {
      msg(e.message);
    }
    btn.disabled = false;
  }

  function apply(kind) {
    var out = modal.querySelector(".ai-result").value.trim();
    if (!out) { msg(tr("no_result","적용할 결과가 없습니다")); return; }
    if (kind === "append") { current.acc.append(out); msg(tr("appended","본문에 추가됨")); }
    else if (kind === "set") {
      if (confirm(tr("confirm_replace","현재 본문을 결과로 바꿀까요?"))) { current.acc.set(out); msg(tr("replaced","본문을 교체함")); }
    }
    else if (kind === "title" && current.titleEl) {
      current.titleEl.value = out.split("\n")[0].replace(/^[-*\d.\s]+/, "").trim();
      msg(tr("title_applied","제목에 적용됨"));
    }
    else if (kind === "summary" && current.summaryEl) {
      current.summaryEl.value = out.replace(/\s*\n\s*/g, " ").trim();
      msg(tr("summary_applied","한 줄 소개에 적용됨"));
    }
    else if (kind === "copy") {
      navigator.clipboard ? navigator.clipboard.writeText(out).then(function () { msg(tr("copied","복사됨")); })
                          : msg(tr("no_clipboard","복사를 지원하지 않는 브라우저"));
    }
  }

  function msg(t) {
    if (modal) modal.querySelector(".ai-msg").textContent = t || "";
  }

  function init() {
    document.querySelectorAll(".ai-bar").forEach(function (bar) {
      var btn = bar.querySelector(".ai-open");
      if (btn) btn.addEventListener("click", function () { open(bar); });
    });
  }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", init);
  else init();
})();
