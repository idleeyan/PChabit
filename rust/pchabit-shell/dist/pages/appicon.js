/* 应用图标辅助（4.12.67）
 *
 * 统一从壳的 `app_icons` 命令批量取图标（32×32 BMP 的 data URL），
 * 进程名 → 图标地址本地缓存；取不到的进程由调用方用首字母占位。
 *
 * 用法：
 *   PCIcons.load([procA, procB], function () { 重新渲染列表 });
 *   PCIcons.get(proc)                  // 有图标返回 data URL，否则 null
 *   PCIcons.add(td, proc, label)       // 在容器开头插入 <img class="ico"> 或首字母占位
 *
 * load 只请求尚未取过的进程；全部命中缓存时不回调，避免「渲染 → 取图标 → 再渲染」死循环。
 */
(function () {
  if (window.PCIcons) return;

  var cache = {};
  var requested = {};

  function key(p) {
    return String(p == null ? '' : p).trim();
  }

  function load(procs, onReady) {
    if (!window.__TAURI__ || !procs || !procs.length) return;
    var todo = [];
    for (var i = 0; i < procs.length; i++) {
      var p = key(procs[i]);
      if (!p || requested[p]) continue;
      requested[p] = true;
      todo.push(p);
    }
    if (!todo.length) return;
    window.__TAURI__.core.invoke('app_icons', { procs: todo })
      .then(function (m) {
        if (m) {
          for (var k in m) {
            if (Object.prototype.hasOwnProperty.call(m, k)) cache[k] = m[k];
          }
        }
        if (typeof onReady === 'function') onReady();
      })
      .catch(function () { });
  }

  function add(host, proc, label) {
    var url = cache[key(proc)];
    var node;
    if (url) {
      node = document.createElement('img');
      node.className = 'ico';
      node.src = url;
      node.alt = '';
    } else {
      node = document.createElement('span');
      node.className = 'ico ph';
      node.textContent = String(label || proc || '?').trim().charAt(0).toUpperCase();
    }
    host.appendChild(node);
    return node;
  }

  window.PCIcons = {
    get: function (proc) { return cache[key(proc)] || null; },
    load: load,
    add: add
  };
})();
