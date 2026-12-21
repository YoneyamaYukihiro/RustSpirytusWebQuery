// 共通部品: 画面の切替（URL と連動）、API 呼び出し、結果テーブル（件数・絞り込み・ページ送り）。
'use strict';
const PAGES = { '/': 'home', '/general': 'general', '/swq/lot': 'lot', '/swq/pken': 'pken', '/swq/scrap': 'scrap', '/swq/timechart': 'timechart', '/swq/map': 'map', '/swq/wfmap': 'wfmap', '/swq/ilmmap': 'ilmmap', '/admin/dbhealth': 'dbhealth', '/admin/actionhistory': 'actionhistory' };
const TITLES = { home: 'SpirytusWebQuery', general: 'General クエリ', lot: 'ロット照会', pken: '不良品照会', scrap: 'スクラップ照会', timechart: 'タイムチャート', map: 'ウェーハマップ', wfmap: 'WF マップ', ilmmap: 'ILM マップ', dbhealth: 'DB 接続確認状況', actionhistory: 'アクション履歴' };
const pageOpeners = {};
const $ = selector => document.querySelector(selector);

function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key === 'className') node.className = value; else if (key === 'text') node.textContent = value; else if (value !== undefined && value !== null) node.setAttribute(key, value);
  }
  node.append(...children.filter(child => child !== null && child !== undefined));
  return node;
}

function showPage(page, push) {
  if (!TITLES[page]) page = 'home';
  for (const section of document.querySelectorAll('.page')) section.hidden = section.id !== 'page-' + page;
  for (const link of document.querySelectorAll('#menu a')) link.classList.toggle('active', link.dataset.page === page);
  document.title = page === 'home' ? 'SpirytusWebQuery' : TITLES[page] + ' - SpirytusWebQuery';
  const path = Object.keys(PAGES).find(p => PAGES[p] === page);
  if (push && location.pathname !== path) history.pushState({ page }, '', path);
  // URL 遷移を伴わない画面切替のため、表示した画面をサーバーに通知してアクセスログに残す。
  fetch('/api/page-view', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ page }) }).catch(() => {});
  if (pageOpeners[page]) pageOpeners[page]();
}

document.addEventListener('click', event => {
  const link = event.target.closest('a[data-page]');
  if (!link || event.ctrlKey || event.metaKey || event.shiftKey || event.button !== 0) return;
  event.preventDefault();
  showPage(link.dataset.page, true);
});
window.addEventListener('popstate', () => showPage(PAGES[location.pathname] || 'home', false));

/** API を呼び出し、JSON を返す。エラー時はサーバーのメッセージで例外にする。 */
async function api(url, options) {
  const response = await fetch(url, options);
  const text = await response.text();
  let body = null;
  try { body = text ? JSON.parse(text) : null; } catch { body = null; }
  if (!response.ok) throw new Error((body && body.error) || text || `エラーが発生しました (${response.status})`);
  return body;
}

function query(params) {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) if (value !== undefined && value !== null && String(value).trim() !== '') search.set(key, String(value).trim());
  return search.toString();
}

function formValues(form) { return Object.fromEntries(new FormData(form).entries()); }

function setStatus(node, text, isError) { node.textContent = text || ''; node.classList.toggle('error', !!isError); }

/** 送信中はボタンを無効にし、状態表示を更新する。 */
async function runWithStatus(form, statusNode, work) {
  const buttons = form ? [...form.querySelectorAll('button')] : [];
  buttons.forEach(b => b.disabled = true);
  setStatus(statusNode, '処理中...');
  try { const message = await work(); setStatus(statusNode, message || ''); }
  catch (error) { setStatus(statusNode, error.message, true); }
  finally { buttons.forEach(b => { if (!b.dataset.keepDisabled) b.disabled = false; }); }
}

function formatDate(date) { return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`; }
function addDays(days) { const d = new Date(); d.setDate(d.getDate() + days); return d; }
function addMonths(months) { const d = new Date(); d.setMonth(d.getMonth() + months); return d; }

/**
 * 結果テーブルを描画する。
 * columns: [{ key, label, numeric, render(row) }]、options: { filter, pageSize, numbered, emptyText }
 */
function renderTable(container, columns, rows, options = {}) {
  container.replaceChildren();
  if (!rows.length) { container.append(el('p', { className: 'empty', text: options.emptyText || 'データがありません。' })); return; }
  const pageSizes = [25, 50, 100, 200];
  let pageSize = options.pageSize || 50, page = 0, filtered = rows;
  const count = el('span');
  const filterInput = options.filter === false ? null : el('input', { type: 'search', placeholder: 'フィルター...', 'aria-label': 'フィルター' });
  const tbody = el('tbody');
  const pageInfo = el('span');
  const prev = el('button', { type: 'button', className: 'secondary', text: '前へ' });
  const next = el('button', { type: 'button', className: 'secondary', text: '次へ' });
  const sizeSelect = el('select', { 'aria-label': '表示件数' }, ...pageSizes.map(size => el('option', { value: size, text: `${size} 件`, ...(size === pageSize ? { selected: 'selected' } : {}) })));
  const cellText = (column, row) => { const value = row[column.key]; return value === null || value === undefined ? '' : String(value); };
  function draw() {
    const pages = Math.max(1, Math.ceil(filtered.length / pageSize));
    page = Math.min(page, pages - 1);
    tbody.replaceChildren();
    filtered.slice(page * pageSize, (page + 1) * pageSize).forEach((row, index) => {
      const tr = el('tr');
      if (options.numbered !== false) tr.append(el('td', { className: 'numeric', text: String(rows.indexOf(row) + 1) }));
      for (const column of columns) {
        const td = el('td', { className: column.numeric ? 'numeric' : '' });
        if (column.render) { const content = column.render(row, index); if (content instanceof Node) td.append(content); else td.textContent = content ?? ''; }
        else td.textContent = cellText(column, row);
        tr.append(td);
      }
      tbody.append(tr);
    });
    count.textContent = filtered.length === rows.length ? `${rows.length} 件` : `${filtered.length} 件（全 ${rows.length} 件）`;
    pageInfo.textContent = `${page + 1} / ${pages} ページ`;
    prev.disabled = page === 0; next.disabled = page >= pages - 1;
  }
  if (filterInput) filterInput.addEventListener('input', () => {
    const term = filterInput.value.trim().toLowerCase();
    filtered = term ? rows.filter(row => columns.some(column => cellText(column, row).toLowerCase().includes(term))) : rows;
    page = 0; draw();
  });
  prev.addEventListener('click', () => { page--; draw(); });
  next.addEventListener('click', () => { page++; draw(); });
  sizeSelect.addEventListener('change', () => { pageSize = Number(sizeSelect.value); page = 0; draw(); });
  const head = el('tr');
  if (options.numbered !== false) head.append(el('th', { className: 'numeric', text: 'No.' }));
  for (const column of columns) head.append(el('th', { className: column.numeric ? 'numeric' : '', text: column.label ?? column.key }));
  container.append(
    el('div', { className: 'table-tools' }, count, filterInput),
    el('div', { className: 'table-wrap', tabindex: '0' }, el('table', {}, el('thead', {}, head), tbody)),
    el('div', { className: 'pager' }, sizeSelect, prev, pageInfo, next));
  draw();
}

/** 列名リストと行オブジェクトの汎用結果（General / WP 一覧など）を描画する。 */
function renderDynamic(container, result, options) {
  renderTable(container, (result.columns || []).map(name => ({ key: name, label: name })), result.rows || [], options);
}

function initCommon() {
  const now = new Date();
  $('#today').textContent = `${now.getFullYear()}/${String(now.getMonth() + 1).padStart(2, '0')}/${String(now.getDate()).padStart(2, '0')}`;
  // 狭い画面ではメニューを閉じた状態で始め、画面を選んだら閉じる。
  const narrow = window.matchMedia('(max-width: 800px)');
  if (narrow.matches) $('.app-layout').classList.add('collapsed');
  $('#menu-toggle').addEventListener('click', () => $('.app-layout').classList.toggle('collapsed'));
  $('#menu').addEventListener('click', event => { if (narrow.matches && event.target.closest('a')) $('.app-layout').classList.add('collapsed'); });
  for (const select of document.querySelectorAll('.target-select')) {
    select.append(new Option('Spirytus (本番)', 'spirytus'), new Option('Spirytus (開発)', 'spirytus_deve'), new Option('Spirytus (PAT)', 'spirytus_pat'));
  }
  // タブ切替（同じ親の中で 1 つのパネルを表示する）。
  for (const tab of document.querySelectorAll('.tab')) tab.addEventListener('click', () => {
    const group = tab.closest('.tabs');
    for (const other of group.querySelectorAll('.tab')) { other.classList.toggle('active', other === tab); document.getElementById(other.dataset.tab).hidden = other !== tab; }
  });
}

document.addEventListener('DOMContentLoaded', () => {
  initCommon();
  if (typeof initPages === 'function') initPages();
  showPage(PAGES[location.pathname] || 'home', false);
});
