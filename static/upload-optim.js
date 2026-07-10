/*!
 * 업로드 이미지 클라이언트 축소 (D-099) — 전송 전에 브라우저 Canvas로 긴 변 2048px·JPEG q82로 줄인다.
 * 전송 바이트 자체가 줄어 업로드가 빨라지고 업로드 한도(D-098) 초과도 완화된다.
 * 서버(media.rs)가 동일 규칙으로 백스톱하므로, JS 미동작 브라우저도 안전하다.
 *
 * 노출 API: window.OndolImage.downscale(fileOrBlob) -> Promise<File|Blob>
 *  - 래스터 이미지(jpeg/png/webp)만 처리, 그 외/GIF/축소 불필요·실패 시 원본 그대로 반환.
 *  - 파일 <input type="file">은 DOMContentLoaded에서 자동 배선되어 선택 즉시 교체된다.
 */
(function () {
  var MAX_EDGE = 2048;
  var QUALITY = 0.82;
  // GIF(애니메이션)는 첫 프레임만 남으므로 제외. 서버 is_raster와 대상 일치.
  var RASTER = /^image\/(jpeg|png|webp)$/;

  function downscale(file) {
    return new Promise(function (resolve) {
      if (!file || !file.type || !RASTER.test(file.type) || !window.createImageBitmap) {
        return resolve(file);
      }
      // imageOrientation:'from-image' → EXIF 방향 보정(세로 사진이 눕지 않게).
      createImageBitmap(file, { imageOrientation: 'from-image' })
        .then(function (bmp) {
          var w = bmp.width, h = bmp.height, longest = Math.max(w, h);
          if (longest <= MAX_EDGE) {
            if (bmp.close) bmp.close();
            return resolve(file); // 이미 충분히 작음 — 재인코딩(화질 손실) 회피
          }
          var s = MAX_EDGE / longest;
          var cw = Math.round(w * s), ch = Math.round(h * s);
          var canvas = document.createElement('canvas');
          canvas.width = cw; canvas.height = ch;
          canvas.getContext('2d').drawImage(bmp, 0, 0, cw, ch);
          if (bmp.close) bmp.close();
          canvas.toBlob(function (blob) {
            if (!blob || blob.size >= file.size) return resolve(file); // 되레 커지면 원본
            var base = (file.name || 'image').replace(/\.[^.]+$/, '');
            try {
              resolve(new File([blob], base + '.jpg', { type: 'image/jpeg', lastModified: Date.now() }));
            } catch (e) {
              // File 생성자 미지원(구형) → Blob에 이름만 부여
              blob.name = base + '.jpg';
              resolve(blob);
            }
          }, 'image/jpeg', QUALITY);
        })
        .catch(function () { resolve(file); });
    });
  }

  window.OndolImage = { downscale: downscale, MAX_EDGE: MAX_EDGE };

  // 파일 입력 자동 배선: change 시 이미지들을 축소해 input.files를 교체.
  function wire(input) {
    if (input.__ondolWired) return;
    input.__ondolWired = true;
    input.addEventListener('change', function () {
      var list = input.files;
      if (!list || !list.length || typeof DataTransfer === 'undefined') return;
      Promise.all(Array.prototype.map.call(list, downscale)).then(function (out) {
        var changed = out.some(function (f, i) { return f !== list[i]; });
        if (!changed) return;
        var dt = new DataTransfer();
        out.forEach(function (f) { dt.items.add(f); });
        input.files = dt.files;
      });
    });
  }

  document.addEventListener('DOMContentLoaded', function () {
    Array.prototype.forEach.call(document.querySelectorAll('input[type="file"]'), wire);
  });
})();
