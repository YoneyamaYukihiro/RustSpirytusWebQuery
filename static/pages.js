// 各画面の処理。移行元 SpirytusWebQuery の Razor 画面に対応する。
'use strict';

// ------------------------------------------------------------ ホーム
function initHome() {
  $('#api-example').textContent = `${location.origin}/api/general/table?schema=spirytus&sql=SELECT+lot_id,pd_id+FROM+lot+WHERE+ROWNUM%3C100`;
}

// ------------------------------------------------------------ General クエリ
function toCsv(result) {
  const quote = value => { const text = value ?? ''; return /[",\r\n]/.test(text) ? `"${text.replace(/"/g, '""')}"` : text; };
  const lines = [result.columns.map(quote).join(',')];
  for (const row of result.rows) lines.push(result.columns.map(c => quote(row[c])).join(','));
  return '\uFEFF' + lines.join('\r\n');
}

function initGeneral() {
  const form = $('#general-form'), status = $('#general-status'), output = $('#general-result'), csv = $('#general-csv');
  let last = null;
  csv.dataset.keepDisabled = '1';
  form.addEventListener('submit', event => {
    event.preventDefault();
    const values = formValues(form);
    if (!values.sql.trim()) { setStatus(status, 'SQL を入力してください。', true); return; }
    output.replaceChildren(); last = null; csv.disabled = true;
    runWithStatus(form, status, async () => {
      const result = await api('/api/general', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ schema: values.schema, sql: values.sql }) });
      last = result; csv.disabled = !result.rows.length;
      renderDynamic(output, result, { emptyText: '結果が 0 件です。' });
      return `結果: ${result.count} 件` + (result.truncated ? '（上限を超えたため以降を省略しました）' : '');
    });
  });
  csv.addEventListener('click', () => {
    if (!last) return;
    const link = el('a', { href: URL.createObjectURL(new Blob([toCsv(last)], { type: 'text/csv' })), download: 'general_query.csv' });
    document.body.append(link); link.click(); link.remove(); URL.revokeObjectURL(link.href);
  });
}

// ------------------------------------------------------------ ロット照会
function initLot() {
  const form = $('#lot-form'), status = $('#lot-status'), output = $('#lot-result');
  const detail = $('#lot-detail');
  async function showDetail(lot, target) {
    detail.hidden = false;
    $('#lot-detail-title').textContent = `ロット: ${lot.lotId}`;
    const params = query({ sbId: lot.sbId, lotId: lot.lotId, target });
    const statusBox = $('#lot-detail-status'), historyBox = $('#lot-detail-history'), obanBox = $('#lot-detail-oban');
    for (const box of [statusBox, historyBox, obanBox]) box.replaceChildren(el('p', { className: 'status-text', text: '取得中...' }));
    detail.scrollIntoView({ behavior: 'smooth', block: 'start' });
    api('/api/lot/status?' + params).then(s => {
      const rows = [['SB ID', s.sbId], ['ロット ID', s.lotId], ['OP ID', s.opId], ['ステップ ID', s.stepId], ['WF 数量', s.wfQty], ['ストップフラグ', s.stopFlag], ['ホールドフラグ', s.holdFlag], ['優先度', s.priority], ['GRB 区分', s.grbClass]];
      statusBox.replaceChildren(el('div', { className: 'table-wrap' }, el('table', {}, el('tbody', {}, ...rows.map(([k, v]) => el('tr', {}, el('th', { text: k }), el('td', { text: v })))))));
    }).catch(e => statusBox.replaceChildren(el('p', { className: 'status-text error', text: e.message })));
    api('/api/lot/history?' + params).then(rows => renderTable(historyBox, [
      { key: 'entryTime', label: '日時' }, { key: 'lotEventId', label: 'イベント' }, { key: 'pdId', label: 'PD ID' }, { key: 'opId', label: 'OP ID' }, { key: 'stepId', label: 'ステップ' }, { key: 'wpId', label: 'WP ID' }], rows, { pageSize: 25 }))
      .catch(e => historyBox.replaceChildren(el('p', { className: 'status-text error', text: e.message })));
    api('/api/lot/oban?' + params).then(rows => renderTable(obanBox, [{ key: 'entryTime', label: '日時' }, { key: 'obanId', label: 'オバン ID' }], rows, { pageSize: 25 }))
      .catch(e => obanBox.replaceChildren(el('p', { className: 'status-text error', text: e.message })));
  }
  form.addEventListener('submit', event => {
    event.preventDefault();
    const values = formValues(form);
    if (!values.pdId.trim() && !values.lotId.trim()) { setStatus(status, 'PD ID またはロット ID を入力してください。', true); return; }
    detail.hidden = true; output.replaceChildren();
    runWithStatus(form, status, async () => {
      const rows = await api('/api/lot?' + query(values));
      renderTable(output, [
        { key: 'sbId', label: 'SB ID' }, { key: 'pdId', label: 'PD ID' }, { key: 'lotId', label: 'ロット ID' }, { key: 'screenSize', label: 'スクリーンサイズ' },
        { key: 'flowClass', label: 'フロー区分' }, { key: 'lpFlag', label: 'LP フラグ' }, { key: 'cfFlag', label: 'CF フラグ' }, { key: 'vaFlag', label: 'VA フラグ' },
        { key: '', label: '操作', render: row => { const b = el('button', { type: 'button', className: 'secondary', text: '詳細' }); b.addEventListener('click', () => showDetail(row, values.target)); return b; } },
      ], rows, { emptyText: '検索結果が 0 件です。' });
      return `ロット一覧: ${rows.length} 件`;
    });
  });
  form.addEventListener('reset', () => { output.replaceChildren(); detail.hidden = true; setStatus(status, ''); });
  $('#lot-detail-close').addEventListener('click', () => { detail.hidden = true; });
}

// ------------------------------------------------------------ 不良品照会（Pken）
function setDefaultPeriod(form, startName, endName, start, end) {
  form.elements[startName].value = formatDate(start); form.elements[endName].value = formatDate(end);
}

function initPken() {
  const form = $('#pken-form'), status = $('#pken-status'), output = $('#pken-result');
  const reset = () => setTimeout(() => setDefaultPeriod(form, 'sDate', 'eDate', addMonths(-1), new Date()));
  reset();
  const highlight = key => row => { const value = row[key] ?? ''; return el('span', { className: value !== '' && value !== '0' ? 'alert' : '', text: value }); };
  form.addEventListener('submit', event => {
    event.preventDefault();
    const values = formValues(form);
    output.replaceChildren();
    runWithStatus(form, status, async () => {
      const url = values.mode === 'wf' ? '/api/pken/wflist' : '/api/pken';
      const rows = await api(url + '?' + query({ lotId: values.lotId, wfId: values.mode === 'wf' ? '' : values.wfId, sDate: values.sDate, eDate: values.eDate, target: values.target }));
      renderTable(output, [
        { key: 'lotId', label: 'ロット ID' }, { key: 'wfId', label: 'WF ID' }, { key: 'odfWfId', label: 'ODF WF ID' }, { key: 'entryTime', label: 'Pken 完了時刻' }, { key: 'pdId', label: 'PD ID' },
        { key: 'chipQty', label: 'チップ数', numeric: true }, { key: 'chipOutQty', label: '出荷数', numeric: true }, { key: 'chipForwardQty', label: 'Forward数', numeric: true },
        { key: 'item0TE1', label: '0TE1', numeric: true, render: highlight('item0TE1') }, { key: 'item0TE2', label: '0TE2', numeric: true, render: highlight('item0TE2') },
      ], rows, { emptyText: '検索結果が 0 件です。' });
      return `結果: ${rows.length} 件`;
    });
  });
  form.addEventListener('reset', () => { output.replaceChildren(); setStatus(status, ''); reset(); });
}

// ------------------------------------------------------------ スクラップ照会
function initScrap() {
  const form = $('#scrap-form'), status = $('#scrap-status'), output = $('#scrap-result'), summary = $('#scrap-summary');
  const reset = () => setTimeout(() => { setDefaultPeriod(form, 'sDate', 'eDate', addMonths(-1), new Date()); $('#scrap-sb').hidden = form.elements.mode.value !== 'chip'; });
  reset();
  form.elements.mode.addEventListener('change', () => { $('#scrap-sb').hidden = form.elements.mode.value !== 'chip'; });
  const sum = (rows, key) => rows.reduce((total, row) => total + (Number.parseInt(row[key], 10) || 0), 0);
  form.addEventListener('submit', event => {
    event.preventDefault();
    const values = formValues(form);
    output.replaceChildren(); summary.hidden = true;
    runWithStatus(form, status, async () => {
      const chip = values.mode === 'chip';
      const rows = await api((chip ? '/api/scrap/chip?' : '/api/scrap?') + query({ sbId: chip ? values.sbId : '', pdId: values.pdId, sDate: values.sDate, eDate: values.eDate, prFlag: values.prFlag, target: values.target }));
      if (rows.length) {
        summary.replaceChildren(...[['総件数', `${rows.length} ロット`], ['WF 数量合計', sum(rows, 'wfQty').toLocaleString()], ['チップ数量合計', sum(rows, 'chipQty').toLocaleString()]]
          .map(([label, value]) => el('div', {}, el('span', { text: label }), el('strong', { text: value }))));
        summary.hidden = false;
      }
      renderTable(output, [
        { key: 'sbId', label: 'SB ID' }, { key: 'lotId', label: 'ロット ID' }, { key: 'pdId', label: 'PD ID' }, { key: 'entryTime', label: 'スクラップ日時' },
        { key: 'wfQty', label: 'WF 数量', numeric: true }, { key: 'chipQty', label: 'チップ数量', numeric: true }, { key: 'scrapQty', label: 'スクラップ数', numeric: true },
        { key: 'scrapCode', label: 'スクラップコード' }, { key: 'scrapName', label: 'スクラップ名' },
      ], rows, { emptyText: '検索結果が 0 件です。' });
      return `スクラップ一覧: ${rows.length} 件`;
    });
  });
  form.addEventListener('reset', () => { output.replaceChildren(); summary.hidden = true; setStatus(status, ''); reset(); });
}

// ------------------------------------------------------------ タイムチャート
function initTimeChart() {
  const form = $('#timechart-form'), status = $('#timechart-status'), tabs = $('#timechart-tabs');
  let pdRequest = 0;
  async function loadPdList() {
    const request = ++pdRequest, values = formValues(form), list = $('#pd-options');
    try {
      const rows = await api('/api/master/pd?' + query({ sbId: values.sbId, target: values.target }));
      if (request !== pdRequest) return;
      list.replaceChildren(...rows.map(r => el('option', { value: r.pdId, label: r.pdName })));
    } catch { if (request === pdRequest) list.replaceChildren(); } // PD 一覧は入力補助のため、取得できなくても検索は可能。
  }
  pageOpeners.timechart = () => { if (!$('#pd-options').children.length) loadPdList(); };
  form.elements.sbId.addEventListener('change', loadPdList);
  form.elements.target.addEventListener('change', loadPdList);
  form.addEventListener('submit', event => {
    event.preventDefault();
    const values = formValues(form);
    tabs.hidden = true;
    runWithStatus(form, status, async () => {
      const params = query(values);
      const [pd, lots, workEnd] = await Promise.allSettled([api('/api/timechart?' + params), api('/api/timechart/lotstatus?' + params), api('/api/timechart/workend?' + params)]);
      const show = (box, settled, columns, options) => { if (settled.status === 'fulfilled') renderTable(box, columns, settled.value, options); else box.replaceChildren(el('p', { className: 'status-text error', text: settled.reason.message })); };
      show($('#tc-pd'), pd, [{ key: 'sbId', label: 'SB ID' }, { key: 'pdId', label: 'PD ID' }, { key: 'opId', label: 'OP ID' }, { key: 'opRpt', label: '標準工程時間(h)', numeric: true }, { key: 'xFactor', label: 'X 係数', numeric: true }, { key: 'productLastDay', label: '最終生産日', numeric: true }], { emptyText: 'PD タイムチャートデータがありません。', pageSize: 100 });
      const flag = (key, label, cls) => row => row[key] === '1' ? el('span', { className: 'badge ' + cls, text: label }) : '';
      show($('#tc-lot'), lots, [{ key: 'sbId', label: 'SB ID' }, { key: 'lotId', label: 'ロット ID' }, { key: 'opId', label: 'OP ID' }, { key: 'stepId', label: 'ステップ' }, { key: 'wfQuantity', label: 'WF 数量', numeric: true }, { key: 'lotStopFlag', label: 'Stop', render: flag('lotStopFlag', 'Stop', 'stop') }, { key: 'lotHoldFlag', label: 'Hold', render: flag('lotHoldFlag', 'Hold', 'hold') }, { key: 'lotPriority', label: '優先度', numeric: true }, { key: 'grbClass', label: 'GRB 区分' }], { emptyText: 'ロットステータスデータがありません。' });
      show($('#tc-workend'), workEnd, [{ key: 'lotId', label: 'ロット ID' }, { key: 'opId', label: 'OP ID' }, { key: 'workEndTime', label: '作業終了時刻' }], { emptyText: '作業終了履歴がありません。' });
      if ([pd, lots, workEnd].every(r => r.status === 'fulfilled')) {
        const endTimes = new Map(workEnd.value.map(r => [r.lotId + '\u0000' + r.opId, r.workEndTime]));
        const columns = [{key:'pdId',label:'機種'}, {key:'opId',label:'大工程'}, {key:'opRpt',label:'実加工時間',numeric:true}, {key:'xFactor',label:'X-Factor',numeric:true}, {key:'productLastDay',label:'LeadTime',numeric:true}, ...lots.value.map((r,i) => ({key:'lot'+i,label:r.lotId}))];
        const rows = pd.value.map(r => Object.assign({}, r, Object.fromEntries(lots.value.map((l,i) => ['lot'+i, endTimes.get(l.lotId + '\u0000' + r.opId) || '']))));
        renderTable($('#tc-matrix'), columns, rows, {pageSize:100});
      } else $('#tc-matrix').replaceChildren(el('p', {className:'status-text error', text:'ロット進捗の作成に必要なデータを取得できませんでした。'}));
      tabs.hidden = false;
      const failed = [pd, lots, workEnd].filter(r => r.status === 'rejected').length;
      if (failed) throw new Error(`${failed} 件の取得に失敗しました。各タブのメッセージを確認してください。`);
      return `PD タイムチャート ${pd.value.length} 件 / ロット ${lots.value.length} 件 / 作業終了 ${workEnd.value.length} 件`;
    });
  });
  form.addEventListener('reset', () => { tabs.hidden = true; setStatus(status, ''); });
}

// ------------------------------------------------------------ チップマップ共通
const CHIP_STATUS = { '1': 'Good', '2': 'NG', '3': 'Forward', '5': 'Rank' };
function chipCell(chipId, chip) {
  const status = chip ? chip.chipStatus : '';
  const title = chip ? `ChipID: ${chipId} / Status: ${status} / Scrap: ${chip.scrapItemId}` : `ChipID: ${chipId} (データなし)`;
  return el('div', { className: 'chip-cell' + (CHIP_STATUS[status] ? ' s' + status : ''), title, text: chipId });
}
function chipSummary(chips) {
  const count = status => chips.filter(c => c.chipStatus === status).length;
  return el('div', { className: 'chip-summary' }, ...[['Good', '1', '#2e7d32'], ['NG', '2', '#c62828'], ['Forward', '3', '#ef6c00'], ['Rank', '5', '#1565c0']]
    .map(([label, status, color]) => el('span', {}, `${label}: `, el('b', { style: `color:${color}`, text: String(count(status)) }))));
}

// レイアウトの各行を使い、チップ ID を移行元と同じ連番で対応付ける。
function chipLayout(chips, layout) {
  const byId = new Map(chips.map(c => [String(c.chipId).slice(-3), c]));
  let serial = 0;
  const rows = layout.map(row => {
    const pads = Array.from({ length: Math.max(0, row.startColumn - 1) }, () => el('div', { className: 'chip-pad' }));
    const cells = Array.from({ length: Math.max(0, row.chipCount) }, () => {
      const id = String(++serial).padStart(3, '0');
      const chip = byId.get(id); byId.delete(id);
      return chipCell(id, chip);
    });
    return el('div', { className: 'chip-row' }, ...pads, ...cells);
  });
  if (byId.size) throw new Error(`レイアウトに対応しないチップ ID が ${byId.size} 件あります。スクリーンサイズを確認してください。`);
  return el('div', {}, ...rows);
}

// ------------------------------------------------------------ ウェーハマップ
function initMap() {
  const form = $('#map-form'), status = $('#map-status'), output = $('#map-result');
  form.addEventListener('submit', event => {
    event.preventDefault();
    const values = formValues(form);
    output.replaceChildren();
    runWithStatus(form, status, async () => {
      const chips = await api('/api/map/chip?' + query(values));
      const { screenSizeId } = await api('/api/map/screen-size?' + query({pdId: values.pdId}));
      const layout = await api('/api/map/layout?' + query({ screenSizeId, target: values.target }));
      if (!layout.length) throw new Error('指定されたスクリーンサイズのマップレイアウトがありません。');
      output.append(el('p', { className: 'status-text', text: `ロット: ${values.lotId} / WF: ${values.wfId} / 全 ${chips.length} チップ` }),
        chipLayout(chips, layout), chipSummary(chips));
      return `全 ${chips.length} チップ`;
    });
  });
}

// ------------------------------------------------------------ WF マップ
function initWfMap() {
  const gaikan = $('#gaikan-form');
  gaikan.addEventListener('submit', event => {
    event.preventDefault();
    const output = $('#gaikan-result'); output.replaceChildren();
    runWithStatus(gaikan, $('#gaikan-status'), async () => {
      const rows = await api('/api/map/gaikan?' + query(formValues(gaikan)));
      renderDynamic(output, { columns: rows.length ? Object.keys(rows[0]) : [], rows });
      return `${rows.length} 件`;
    });
  });
  const wfQuery = $('#wfquery-form');
  wfQuery.addEventListener('submit', event => {
    event.preventDefault();
    const values = formValues(wfQuery), output = $('#wfquery-result'), status = $('#wfquery-status');
    if (!values.sql.trim()) { setStatus(status, 'SQL を入力してください。', true); return; }
    output.replaceChildren();
    runWithStatus(wfQuery, status, async () => {
      const result = await api('/api/general', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(values) });
      renderDynamic(output, result);
      return `結果: ${result.count} 件` + (result.truncated ? '（上限を超えたため以降を省略しました）' : '');
    });
  });
  const wp = $('#wp-form');
  wp.addEventListener('submit', event => {
    event.preventDefault();
    const output = $('#wp-result'); output.replaceChildren();
    runWithStatus(wp, $('#wp-status'), async () => { const result = await api('/api/map/wp?' + query(formValues(wp))); renderDynamic(output, result); return `${result.rows.length} 件`; });
  });
  const wpEvent = $('#wpevent-form');
  setDefaultPeriod(wpEvent, 'startDate', 'endDate', addDays(-7), addDays(1));
  wpEvent.addEventListener('submit', event => {
    event.preventDefault();
    const output = $('#wpevent-result'); output.replaceChildren();
    runWithStatus(wpEvent, $('#wpevent-status'), async () => { const result = await api('/api/map/wp/event?' + query(formValues(wpEvent))); renderDynamic(output, result); return `${result.rows.length} 件`; });
  });
}

// ------------------------------------------------------------ ILM マップ
const EQ_TYPE_NAMES = { 6: '電極機', 19: '射方蒸着', 20: '表面処理', 27: 'ILM 装置' };
function formatIsoTime(value) { return value ? value.replace('T', ' ').replace(/-/g, '/') : '-'; }

function initIlmMap() {
  const form = $('#ilm-form'), status = $('#ilm-status'), tabs = $('#ilm-tabs');
  form.addEventListener('submit', event => {
    event.preventDefault();
    const values = formValues(form);
    tabs.hidden = true;
    runWithStatus(form, status, async () => {
      const base = { sbId: values.sbId, lotId: values.lotId, wfId: values.wfId, target: values.target };
      const [chipsResult, point, proc] = await Promise.allSettled([
        values.sbId.trim() && values.lotId.trim() ? api('/api/map/chip?' + query(base)) : Promise.resolve([]),
        api('/api/map/ilm/point?' + query(base)), api('/api/map/ilm/proc?' + query(base))]);
      const chipBox = $('#ilm-chip'), pointBox = $('#ilm-point'), procBox = $('#ilm-proc');
      const errorText = settled => el('p', { className: 'status-text error', text: settled.reason.message });
      chipBox.replaceChildren();
      if (chipsResult.status === 'rejected') chipBox.append(errorText(chipsResult));
      else {
        const chips = chipsResult.value;
        const screen = values.screenSizeId.trim();
        const layout = screen ? await api('/api/map/layout?' + query({ screenSizeId: screen, target: values.target })).catch(e => { chipBox.append(el('p', { className: 'status-text error', text: e.message })); return []; }) : [];
        if (!chips.length || !layout.length) chipBox.append(el('p', { className: 'empty', text: 'チップデータまたはマップレイアウトがありません。チップマップにはロット ID とスクリーンサイズ ID が必要です。' }));
        else {
          try { chipBox.append(el('p', { className: 'status-text', text: `WF: ${values.wfId} / 全 ${chips.length} チップ / スクリーンサイズ: ${screen}` }), chipLayout(chips, layout), chipSummary(chips)); }
          catch (error) { chipBox.append(el('p', { className: 'status-text error', text: error.message })); }
        }
      }
      const toRows = (settled, keyName) => Object.entries(settled.value).map(([key, value]) => ({ [keyName]: key, time: formatIsoTime(value) }));
      if (point.status === 'rejected') pointBox.replaceChildren(errorText(point));
      else renderTable(pointBox, [{ key: 'eqType', label: 'EQ タイプ' }, { key: '', label: '装置種別', render: r => EQ_TYPE_NAMES[r.eqType] || `EQ_TYPE=${r.eqType}` }, { key: 'time', label: '最終作業終了時刻' }], toRows(point, 'eqType'), { filter: false, numbered: false, emptyText: 'ILM ポイントデータがありません。' });
      if (proc.status === 'rejected') procBox.replaceChildren(errorText(proc));
      else renderTable(procBox, [{ key: 'order', label: '処理順', numeric: true }, { key: 'time', label: 'ILM 処理時刻' }], toRows(proc, 'order'), { filter: false, numbered: false, emptyText: 'ILM 処理データがありません。' });
      tabs.hidden = false;
      const failed = [chipsResult, point, proc].filter(r => r.status === 'rejected').length;
      if (failed) throw new Error(`${failed} 件の取得に失敗しました。各タブのメッセージを確認してください。`);
      return '';
    });
  });
  form.addEventListener('reset', () => { tabs.hidden = true; setStatus(status, ''); });
}

// ------------------------------------------------------------ DB 接続確認状況
function initDbHealth() {
  const form = $('#dbhealth-form'), status = $('#dbhealth-status'), tbody = $('#dbhealth-rows');
  let entries = [];
  function renderRows() {
    tbody.replaceChildren(...entries.map(entry => {
      const badge = entry.state === 'ok' ? el('span', { className: 'badge ok', text: 'OK' }) : entry.state === 'error' ? el('span', { className: 'badge ng', text: 'エラー' }) : el('span', { className: 'badge wait', text: entry.state === 'checking' ? '確認中' : '未確認' });
      const button = el('button', { type: 'button', className: 'secondary', text: '確認' });
      button.disabled = entry.state === 'checking';
      button.addEventListener('click', () => check(entry).then(renderRows));
      return el('tr', {}, el('td', {}, el('b', { text: entry.info.name })), el('td', { text: entry.info.db_type }), el('td', { text: entry.info.data_source || '（未設定）' }), el('td', { text: entry.info.db_user }),
        el('td', {}, badge), el('td', { className: 'numeric', text: entry.elapsed === null ? '-' : `${entry.elapsed} ms` }), el('td', { className: 'message' + (entry.state === 'error' ? ' alert' : ''), text: entry.message }), el('td', {}, button));
    }));
  }
  async function check(entry) {
    entry.state = 'checking'; entry.message = '確認中...'; entry.elapsed = null; renderRows();
    try {
      const result = await api(`/api/admin/db/${encodeURIComponent(entry.info.name)}/check?` + query({ timeout: form.elements.timeout.value }));
      entry.state = result.ok ? 'ok' : 'error'; entry.message = result.message; entry.elapsed = result.elapsed_ms;
    } catch (error) { entry.state = 'error'; entry.message = error.message; }
  }
  pageOpeners.dbhealth = async () => {
    if (entries.length) return;
    try { entries = (await api('/api/admin/db')).map(info => ({ info, state: 'pending', message: info.configured ? '未確認' : '接続先が設定されていません', elapsed: null })); renderRows(); }
    catch (error) { setStatus(status, error.message, true); }
  };
  form.addEventListener('submit', event => {
    event.preventDefault();
    runWithStatus(form, status, async () => {
      await Promise.all(entries.map(check)); renderRows();
      const ok = entries.filter(e => e.state === 'ok').length, now = new Date();
      const at = `${formatDate(now).replace(/-/g, '/')} ${now.toTimeString().slice(0, 8)}`;
      return ok === entries.length ? `全 ${entries.length} DB に正常接続できました。（確認日時: ${at}）` : `正常: ${ok} / ${entries.length}、エラー: ${entries.length - ok}（確認日時: ${at}）`;
    });
  });
}

// ------------------------------------------------------------ アクション履歴
function initActionHistory() {
  const form = $('#history-form'), status = $('#history-status'), output = $('#history-result');
  const load = () => runWithStatus(form, status, async () => {
    const rows = await api('/api/admin/action-history?limit=500');
    renderTable(output, [{ key: 'incNum', label: 'No.', numeric: true }, { key: 'entryTime', label: '日時' }, { key: 'schemaName', label: 'スキーマ' }, { key: 'actionName', label: 'アクション' }, { key: 'remoteAddress', label: 'IPアドレス' }, { key: 'remotePort', label: 'ポート', numeric: true }, { key: 'comment', label: 'コメント' }], rows, { numbered: false, emptyText: '履歴がありません。' });
    return `${rows.length} 件`;
  });
  let loaded = false;
  pageOpeners.actionhistory = () => { if (!loaded) { loaded = true; load(); } };
  form.addEventListener('submit', event => { event.preventDefault(); load(); });
}

function initPages() {
  initHome(); initGeneral(); initLot(); initPken(); initScrap(); initTimeChart(); initMap(); initWfMap(); initIlmMap(); initDbHealth(); initActionHistory();
}
