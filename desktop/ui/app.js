"use strict";
const invoke = (command, args) => window.__TAURI__.core.invoke(command, args);
function byId(id) {
    const node = document.getElementById(id);
    if (!node)
        throw Error('Missing element ' + id);
    return node;
}
const input = (id) => byId(id);
const dialog = (id) => byId(id);
const button = (id) => byId(id);
const text = (id, value) => { byId(id).textContent = value; };
const numberFormat = new Intl.NumberFormat();
const count = (n) => numberFormat.format(n);
const selectBox = (id) => byId(id);
const navigate = selectBox('view-mode');
function explore(refresh, change, save) {
    const panel = byId('analysis'), group = selectBox('group'), measure = selectBox('measure'), mode = selectBox('chart-mode');
    const split = selectBox('split');
    const multi = () => ['stack', 'diagram'].includes(mode.value);
    const tables = selectBox('table-name'), clear = byId('active-filters'), ruleField = selectBox('rule-field');
    const op = selectBox('rule-op'), value = input('rule-text'), toggle = button('chart-toggle');
    let rules = [], sort = '', desc = false, summary = null, matched = 0, available = false;
    let saving = false, keys = [];
    const colors = ['#ef9c55', '#60b4a4', '#8299ee', '#c990cf', '#debe58', '#5fa6cf', '#ba8170', '#98af68', '#999'];
    const quick = ['folder', 'file', 'scope'];
    function scope() {
        quick.forEach(k => button('choose-' + k + '-filter').hidden = !keys.includes(k));
        byId('scope-tools').hidden = !quick.some(k => keys.includes(k)) && !byId('timing').textContent;
    }
    function suggestions() {
        const field = ruleField.value;
        const values = new Set();
        if (field === group.value && summary)
            summary.items.forEach(b => values.add(b.name));
        const head = Array.from(byId('head-row').querySelectorAll('button')).findIndex(b => b.dataset.field === field);
        if (head >= 0)
            for (const row of byId('visible').children) {
                const v = row.children[head + 1]?.textContent;
                if (v && v.length < 160)
                    values.add(v);
            }
        byId('rule-values').replaceChildren(...Array.from(values, v => new Option(v, v)));
    }
    function filterField(name) {
        if (!available)
            return;
        if (name)
            ruleField.value = name;
        op.value = name ? 'eq' : 'has';
        value.type = 'text';
        value.disabled = false;
        value.required = true;
        value.value = '';
        suggestions();
        dialog('rule-modal').showModal();
        if (name)
            value.focus();
    }
    ruleField.onchange = suggestions;
    for (const k of quick)
        button('choose-' + k + '-filter').onclick = () => filterField(k);
    const operators = { eq: '=', ne: '≠', has: 'contains', empty: 'is empty', min: '≥', max: '≤' };
    function options() {
        if (!rules.length && !sort && panel.hidden)
            return null;
        return { filters: rules, sort, desc, group: panel.hidden ? '' : group.value, measure: measure.value, split: multi() ? split.value : '' };
    }
    function chip(label, action) {
        const b = document.createElement('button');
        b.className = 'button';
        b.textContent = label + ' ×';
        b.title = 'Remove ' + label;
        b.onclick = () => { action(); run(); };
        clear.append(b);
    }
    function displayRules() {
        clear.replaceChildren();
        rules.forEach((r, i) => chip(r.field + ' ' + operators[r.op] + ' ' + r.value, () => rules.splice(i, 1)));
        if (sort)
            chip(sort + (desc ? ' ↓' : ' ↑'), () => { sort = ''; desc = false; });
        if (rules.length || sort) {
            const reset = document.createElement('button');
            reset.className = 'button';
            reset.textContent = 'Clear all';
            reset.id = 'reset-rules';
            reset.onclick = () => { rules = []; sort = ''; desc = false; input('find').value = ''; run(); };
            clear.append(reset);
        }
        button('filter-toggle').textContent = rules.length ? 'Filters · ' + rules.length : 'Filters';
    }
    function run() { displayRules(); refresh(); }
    function add(rule) {
        if (!rules.some(r => r.field === rule.field && r.op === rule.op && r.value === rule.value))
            rules.push(rule);
        run();
    }
    function order(field) {
        if (!available)
            return;
        if (sort === field) {
            if (desc) {
                sort = '';
                desc = false;
            }
            else
                desc = true;
        }
        else {
            sort = field;
            desc = false;
        }
        run();
    }
    function heading(field) { return field + (field === sort ? (desc ? ' ↓' : ' ↑') : ''); }
    function fields(names) {
        if (keys.length || !names.length)
            return;
        keys = names.slice();
        scope();
        const fill = (target) => target.replaceChildren(...keys.map(k => new Option(k, k)));
        fill(group);
        fill(measure);
        fill(ruleField);
        fill(split);
        measure.prepend(new Option('Row count', ''));
        measure.value = '';
        group.value = ['group', 'folder', 'file', 'scope', 'status', 'class'].find(k => keys.includes(k)) || keys[0];
        split.value = keys.find(k => k !== group.value) || keys[0];
        enable();
    }
    function enable() {
        toggle.disabled = button('filter-toggle').disabled = !available || !keys.length;
        button('export').disabled = !available || !matched || saving || !keys.length;
    }
    function showGraph() {
        const area = byId('distribution');
        area.replaceChildren();
        const stats = summary;
        if (panel.hidden || !stats)
            return;
        if (stats.overflow) {
            text('chart-info', 'Too many categories or very long labels. Choose another column.');
            return;
        }
        const top = stats.items.slice(0, mode.value === 'rank' ? 100 : 8);
        const percent = (v) => stats.sum ? (100 * v / stats.sum).toFixed(1) + '%' : '—';
        const rest = Math.max(0, stats.sum - top.reduce((a, r) => a + r.value, 0));
        text('chart-info', count(matched) + ' rows · ' + count(stats.distinct) + ' groups · ' + (measure.value ? 'Σ ' + count(stats.sum) + ' (' + count(stats.valid) + ' valid) · ' : '') + 'Top ' + top.length);
        if (!top.length) {
            area.textContent = 'No results';
            return;
        }
        if (multi()) {
            const map = document.createElement('div');
            map.className = 'breakdown ' + mode.value;
            const palette = new Map();
            for (const bucket of top) {
                const branch = document.createElement('div');
                branch.className = 'branch';
                const parent = document.createElement('button');
                parent.className = 'parent';
                parent.textContent = (bucket.name || '(empty)') + ' · ' + count(bucket.value);
                parent.title = parent.textContent;
                parent.onclick = () => add({ field: group.value, op: 'eq', value: bucket.name });
                branch.append(parent);
                const values = document.createElement('div');
                values.className = 'leaves';
                const slices = [...bucket.children];
                const other = bucket.value - slices.reduce((n, [, v]) => n + v, 0);
                if (other > 1e-8)
                    slices.push(['Other', other]);
                slices.forEach(([name, amount], i) => {
                    const leaf = document.createElement('button');
                    const remainder = i === bucket.children.length;
                    const pct = bucket.value ? 100 * amount / bucket.value : 0;
                    if (!palette.has(name))
                        palette.set(name, colors[palette.size % 8]);
                    leaf.style.setProperty('--key', remainder ? '#999' : palette.get(name));
                    leaf.style.setProperty('--weight', String(pct));
                    leaf.disabled = remainder;
                    leaf.title = (name || '(empty)') + ' · ' + count(amount) + ' · ' + pct.toFixed(1) + '%';
                    leaf.setAttribute('aria-label', leaf.title);
                    leaf.textContent = mode.value === 'diagram' ? leaf.title : (pct >= 9 ? leaf.title : '');
                    leaf.onclick = () => {
                        rules.push({ field: group.value, op: 'eq', value: bucket.name });
                        add({ field: split.value, op: 'eq', value: name });
                    };
                    values.append(leaf);
                });
                branch.append(values);
                map.append(branch);
            }
            area.append(map);
            return;
        }
        const chart = document.createElement('div');
        chart.className = 'bucket-list ' + mode.value;
        const max = Math.max(1, ...top.map(b => b.value));
        let acc = 0;
        const segments = [];
        if (mode.value === 'rank') {
            const head = document.createElement('div');
            head.className = 'bucket rank-head';
            for (const label of ['Group', 'Rows', 'Value', 'Share', 'Cumulative']) {
                const span = document.createElement('span');
                span.textContent = label;
                head.append(span);
            }
            chart.append(head);
        }
        top.forEach((b, i) => {
            const btn = document.createElement('button');
            btn.className = 'bucket';
            btn.title = b.name || '(empty)';
            const color = colors[i % 8];
            btn.style.setProperty('--key', color);
            const from = acc;
            acc += b.value;
            if (stats.sum)
                segments.push(color + ' ' + (100 * from / stats.sum) + '% ' + (100 * acc / stats.sum) + '%');
            const pieces = mode.value === 'rank' ? [b.name || '(empty)', count(b.rows), count(b.value), percent(b.value), percent(acc)] : [b.name || '(empty)', count(b.value), percent(b.value)];
            for (const s of pieces) {
                const span = document.createElement('span');
                span.textContent = s;
                btn.append(span);
            }
            if (mode.value === 'bars') {
                const track = document.createElement('i');
                track.style.setProperty('--fraction', 100 * b.value / max + '%');
                btn.append(track);
            }
            btn.onclick = () => add({ field: group.value, op: 'eq', value: b.name });
            chart.append(btn);
        });
        if (mode.value === 'ring' && stats.sum) {
            if (rest)
                segments.push(colors[8] + ' ' + (100 * acc / stats.sum) + '% 100%');
            const ring = document.createElement('div');
            ring.className = 'distribution-ring';
            ring.style.background = 'conic-gradient(' + segments.join(',') + ')';
            const center = document.createElement('b');
            center.textContent = count(stats.sum);
            ring.append(center);
            area.append(ring);
        }
        if (rest > 0) {
            const footer = document.createElement('small');
            footer.textContent = 'Remaining groups · ' + count(rest) + ' · ' + percent(rest);
            chart.append(footer);
        }
        area.append(chart);
    }
    function pending() {
        available = false;
        enable();
        text('report-note', '');
        if (!panel.hidden) {
            summary = null;
            text('chart-info', 'Updating…');
            text('distribution', '');
        }
    }
    function sync(state) {
        if (!state.done)
            return;
        text('timing', state.timing.map(([key, n]) => key.replace('_seconds', '').replaceAll('_', ' ') + ' ' + count(n) + ' s').join(' · '));
        scope();
        if (tables.options.length !== state.tables.length) {
            tables.replaceChildren(...state.tables.map(t => new Option(t, t)));
            tables.hidden = state.tables.length < 2;
        }
        tables.value = state.table;
        if (state.searching)
            return;
        available = true;
        summary = state.stats;
        matched = state.count;
        if (summary?.error) {
            text('report-error', summary.error);
            summary = null;
        }
        enable();
        showGraph();
    }
    function reset() {
        byId('scope-tools').hidden = true;
        text('timing', '');
        keys = [];
        rules = [];
        sort = '';
        desc = false;
        summary = null;
        panel.hidden = true;
        toggle.setAttribute('aria-expanded', 'false');
        mode.value = 'bars';
        byId('split-label').hidden = true;
        tables.replaceChildren();
        tables.hidden = true;
        displayRules();
        pending();
        navigate.value = 'scroll';
        byId('pager').hidden = true;
    }
    button('report-theme').onclick = () => button('theme').click();
    tables.onchange = () => change(tables.value);
    mode.onchange = () => {
        const changed = byId('split-label').hidden === multi();
        byId('split-label').hidden = !multi();
        if (changed)
            run();
        else
            showGraph();
    };
    split.onchange = group.onchange = measure.onchange = run;
    toggle.onclick = () => { panel.hidden = !panel.hidden; toggle.setAttribute('aria-expanded', String(!panel.hidden)); run(); };
    button('filter-toggle').onclick = () => filterField('');
    button('rule-close').onclick = () => dialog('rule-modal').close();
    op.onchange = () => {
        value.disabled = op.value === 'empty';
        value.required = !value.disabled;
        value.type = ['min', 'max'].includes(op.value) ? 'number' : 'text';
        value.step = 'any';
    };
    byId('rule-form').onsubmit = e => {
        e.preventDefault();
        dialog('rule-modal').close();
        add({ field: ruleField.value, op: op.value, value: value.disabled ? '' : value.value });
    };
    button('export').onclick = () => {
        text('export-info', count(matched) + ' rows selected');
        dialog('export-modal').showModal();
    };
    button('export-close').onclick = () => dialog('export-modal').close();
    for (const fmt of ['csv', 'jsonl'])
        button('export-' + fmt).onclick = () => {
            dialog('export-modal').close();
            saving = true;
            enable();
            text('report-note', 'Saving…');
            save(fmt, selectBox('export-fields').value === 'all');
        };
    function exported(message) { saving = false; enable(); text('report-note', message); }
    window.addEventListener('report-export', event => {
        const result = event.detail;
        exported(result.error || count(result.count) + ' rows exported');
    });
    return { filterField, fields, order, heading, options, pending, sync, reset, exported };
}
const viewer = (() => {
    const root = dialog('viewer'), list = byId('viewport'), canvas = byId('canvas'), body = byId('visible');
    const search = input('find'), jump = input('jump');
    const rowHeight = 36, block = 64, maxPixels = 8000000;
    let session = 0, revision = 0, total = 0, frame = 0, pollTimer = 0, debounce = 0, renderId = 0;
    let columns = [], painted = '', ready = false, detailId = 0;
    let schema = [], selected = [], recordText = '', part = 0;
    let pageStart = 0;
    const perPage = 50;
    const tools = explore(() => { clearTimeout(debounce); void find(); }, changeTable, save);
    function paged() { return navigate.value === 'pages'; }
    function windowSize() { return paged() ? Math.min(perPage, Math.max(0, total - pageStart)) : total; }
    function updatePager() {
        byId('pager').hidden = !paged();
        button('page-back').disabled = pageStart === 0;
        button('page-next').disabled = pageStart + perPage >= total;
        text('page-number', count(total ? 1 + Math.floor(pageStart / perPage) : 0) + ' / ' + count(Math.ceil(total / perPage)));
        canvas.style.height = Math.min(maxPixels, windowSize() * rowHeight) + 'px';
    }
    function go(i) {
        if (paged()) {
            pageStart = Math.floor(Math.max(0, Math.min(i, total - 1)) / perPage) * perPage;
            updatePager();
        }
        seek(i - pageStart);
    }
    navigate.onchange = () => { pageStart = 0; updatePager(); seek(0); };
    button('page-back').onclick = () => go(pageStart - perPage);
    button('page-next').onclick = () => go(pageStart + perPage);
    async function changeTable(name) {
        clearTimeout(debounce);
        clearTimeout(pollTimer);
        root.dataset.busy = 'true';
        selectBox('table-name').disabled = true;
        const old = session;
        try {
            const next = await invoke('switch_table', { session, name });
            if (old !== session)
                return;
            session = next;
            revision = 0;
            ready = false;
            pageStart = 0;
            columns = [];
            selected = [];
            schema = [];
            search.value = '';
            jump.value = '';
            search.disabled = true;
            tools.reset();
            invalidate();
            updateCount(0);
            list.scrollTo(0, 0);
            button('columns').disabled = true;
            byId('head-row').replaceChildren();
            text('report-error', '');
            text('no-results', '');
            void check();
        }
        catch (e) {
            fail(e);
        }
        finally {
            selectBox('table-name').disabled = false;
        }
    }
    async function save(format, all) {
        try {
            const started = await invoke('export_rows', { session, revision, fields: all ? schema.slice(0, 256) : columns, format });
            if (!started)
                tools.exported('');
        }
        catch (e) {
            tools.exported(String(e));
        }
    }
    const chunk = 50000;
    function showPart(i) {
        part = i;
        const pages = Math.ceil(recordText.length / chunk);
        byId('record-pager').hidden = pages <= 1;
        button('record-back').disabled = i === 0;
        button('record-next').disabled = i >= pages - 1;
        text('record-part', (i + 1) + ' / ' + pages);
        text('record-text', recordText.slice(i * chunk, (i + 1) * chunk));
        byId('record-text').scrollTop = 0;
    }
    button('record-back').onclick = () => showPart(part - 1);
    button('record-next').onclick = () => showPart(part + 1);
    const structured = byId('record-fields');
    function detailMode(raw) {
        structured.hidden = raw;
        byId('record-text').hidden = !raw;
        byId('record-pager').hidden = !raw || recordText.length <= chunk;
        text('record-toggle', raw ? 'Fields' : 'JSON');
    }
    button('record-toggle').onclick = () => detailMode(!structured.hidden);
    function fieldsOf(record, depth = 0) {
        const dl = document.createElement('dl');
        if (record === null || typeof record !== 'object')
            return dl;
        for (const [key, val] of Object.entries(record).slice(0, 256)) {
            const dt = document.createElement('dt'), dd = document.createElement('dd');
            dt.textContent = key;
            if (val !== null && typeof val === 'object' && depth < 8) {
                const details = document.createElement('details'), summary = document.createElement('summary');
                summary.textContent = count(Object.keys(val).length) + (Array.isArray(val) ? ' items' : ' fields');
                details.append(summary);
                details.ontoggle = () => { if (details.open && details.children.length === 1)
                    details.append(fieldsOf(val, depth + 1)); };
                dd.append(details);
            }
            else
                dd.textContent = typeof val === 'object' ? JSON.stringify(val) : String(val);
            dl.append(dt, dd);
        }
        return dl;
    }
    dialog('record').onclose = () => { recordText = ''; text('record-text', ''); structured.replaceChildren(); };
    const picker = dialog('column-modal');
    button('columns-close').onclick = () => picker.close();
    button('columns').onclick = () => {
        const keys = Array.from(new Set([...columns, ...schema]));
        const chosen = new Set(columns);
        const boxes = keys.map(key => {
            const label = document.createElement('label'), box = document.createElement('input');
            box.type = 'checkbox';
            box.checked = chosen.has(key);
            label.append(box, document.createTextNode(' ' + key));
            box.onchange = () => {
                if (box.checked)
                    chosen.add(key);
                else
                    chosen.delete(key);
                update();
            };
            return label;
        });
        function update() {
            button('columns-apply').disabled = chosen.size === 0;
            boxes.forEach(label => {
                const box = label.querySelector('input');
                box.disabled = chosen.size >= 12 && !box.checked;
            });
        }
        byId('column-list').replaceChildren(...boxes);
        update();
        button('columns-apply').onclick = () => {
            selected = [...chosen];
            columns = [];
            invalidate();
            schedule();
            picker.close();
        };
        picker.showModal();
    };
    const cache = new Map();
    const fail = (error) => { text('report-error', String(error)); root.dataset.busy = 'false'; };
    const page = (index) => {
        const previous = cache.get(index);
        if (previous)
            return previous;
        const promise = invoke('report_rows', { session, revision, start: index * block, detail: false, columns: selected });
        cache.set(index, promise);
        if (cache.size > 6)
            cache.delete(cache.keys().next().value);
        return promise;
    };
    function invalidate() {
        cache.clear();
        renderId++;
        painted = '';
        body.replaceChildren();
    }
    function scrollRange() { return Math.max(0, list.scrollHeight - list.clientHeight); }
    function virtualRange() { return Math.max(0, windowSize() * rowHeight - list.clientHeight); }
    function seek(i) {
        list.scrollTop = scrollRange() * Math.max(0, Math.min(virtualRange(), i * rowHeight)) / (virtualRange() || 1);
        schedule();
    }
    async function detail(index) {
        const ticket = ++detailId;
        try {
            const row = await invoke('report_rows', { session, revision, start: index, detail: true });
            if (ticket !== detailId || !root.open)
                return;
            text('record-title', 'Row ' + count(row.id));
            // Format outside quoted strings without rounding large numeric identifiers.
            recordText = row.text.length > chunk ? row.text : row.text.replace(/"(?:[^"\\]|\\.)*"|,/g, m => m === ',' ? ',\n' : m);
            showPart(0);
            const raw = row.text.length > chunk;
            button('record-toggle').hidden = raw;
            structured.replaceChildren();
            if (!raw)
                structured.append(fieldsOf(JSON.parse(row.text)));
            detailMode(raw);
            dialog('record').showModal();
        }
        catch (e) {
            if (ticket === detailId)
                fail(e);
        }
    }
    function line(values, index) {
        const node = document.createElement(index === undefined ? 'div' : 'button');
        node.className = 'table-line';
        if (index !== undefined) {
            node.dataset.index = String(index);
            node.onclick = () => detail(index);
        }
        for (const value of values) {
            const cell = document.createElement('span');
            if (index === undefined && node.children.length) {
                const sort = document.createElement('button');
                sort.textContent = tools.heading(value);
                sort.dataset.field = value;
                sort.title = 'Sort by ' + value + ' · Right-click to filter';
                sort.oncontextmenu = e => { e.preventDefault(); tools.filterField(value); };
                sort.onclick = () => tools.order(value);
                cell.append(sort);
            }
            else
                cell.textContent = value;
            cell.title = value;
            node.append(cell);
        }
        return node;
    }
    async function draw() {
        frame = 0;
        if (!root.open || !total)
            return;
        const y = list.scrollTop * virtualRange() / (scrollRange() || 1);
        const first = pageStart + Math.floor(y / rowHeight);
        const start = Math.max(pageStart, first - 8), end = pageStart + Math.min(windowSize(), Math.ceil((y + list.clientHeight) / rowHeight) + 8);
        const signature = [start, end, revision].join(':');
        text('position', count(first + 1) + ' – ' + count(pageStart + Math.min(windowSize(), Math.ceil((y + list.clientHeight) / rowHeight))) + ' of ' + count(total));
        if (painted === signature) {
            body.style.transform = 'translateY(' + Math.round(list.scrollTop + (start - pageStart) * rowHeight - y) + 'px)';
            return;
        }
        const ticket = ++renderId;
        const base = Math.floor(start / block);
        try {
            const parts = await Promise.all(Array.from({ length: Math.ceil(end / block) - base }, (_, i) => page(base + i)));
            if (ticket !== renderId || !root.open)
                return;
            const rows = parts.flat().slice(start - base * block, end - base * block);
            if (!columns.length && rows.length) {
                schema = Array.from(new Set([...schema, ...rows.flatMap(r => [...r.keys, ...r.cells.map(c => c[0])])]));
                tools.fields(schema);
                columns = selected.length ? selected : schema.slice(0, 12);
                button('columns').disabled = !columns.length;
                const widths = '84px ' + columns.map(() => 'minmax(160px,1fr)').join(' ');
                root.style.setProperty('--widths', widths);
                root.style.setProperty('--grid-width', (84 + columns.length * 160) + 'px');
                byId('head-row').replaceChildren(line(['#', ...columns]));
            }
            const keep = new Map(Array.from(body.children, node => [Number(node.dataset.index), node]));
            const nodes = [];
            rows.forEach((row, i) => {
                const old = keep.get(start + i);
                if (old) {
                    nodes.push(old);
                    return;
                }
                const cells = new Map(row.cells);
                nodes.push(line([count(row.id), ...columns.map(key => cells.get(key) ?? '')], start + i));
            });
            body.style.transform = 'translateY(' + Math.round(list.scrollTop + (start - pageStart) * rowHeight - y) + 'px)';
            for (const [index, node] of keep)
                if (index < start || index >= end)
                    node.remove();
            nodes.forEach((node, i) => { if (body.children[i] !== node)
                body.insertBefore(node, body.children[i] ?? null); });
            painted = signature;
            if (ready && (base + 1) * block < total)
                void page(base + 1).catch(() => { });
        }
        catch (e) {
            if (ticket === renderId)
                fail(e);
        }
    }
    function schedule() {
        if (!frame)
            frame = requestAnimationFrame(draw);
    }
    list.addEventListener('scroll', () => {
        byId('head-row').scrollLeft = list.scrollLeft;
        schedule();
    }, { passive: true });
    new ResizeObserver(schedule).observe(list);
    function updateCount(n) {
        if (n !== total) {
            if (total % block !== 0)
                cache.delete(Math.floor(total / block));
            total = n;
            updatePager();
        }
        if (!n) {
            body.replaceChildren();
            text('position', '0 rows');
        }
        jump.max = String(n);
        schedule();
    }
    async function check() {
        const id = session, version = revision;
        if (!session)
            return;
        try {
            const state = await invoke('report_state', { session, close: false });
            if (session !== id || revision !== version || state.revision !== version)
                return;
            if (state.error) {
                invalidate();
                updateCount(0);
                fail(state.error);
                return;
            }
            ready = state.done && !state.searching;
            search.disabled = !state.done;
            tools.sync(state);
            root.dataset.busy = String(!ready);
            updateCount(state.count);
            text('index-state', !state.done ? 'Indexing · ' + count(state.total) + ' rows' :
                state.searching ? 'Searching · ' + Math.floor(100 * state.searched / Math.max(state.total, 1)) + '%' :
                    search.value.trim() ? count(state.count) + ' matches in ' + count(state.total) + ' rows' : count(state.total) + ' rows');
            text('no-results', ready && !total ? 'No rows found' : '');
            if (!ready)
                pollTimer = window.setTimeout(check, 45);
        }
        catch (e) {
            if (session === id)
                fail(e);
        }
    }
    async function find() {
        clearTimeout(pollTimer);
        const version = ++revision;
        const id = session;
        ready = false;
        root.dataset.busy = "true";
        pageStart = 0;
        tools.pending();
        invalidate();
        updateCount(0);
        list.scrollTop = 0;
        if (columns.length)
            byId('head-row').replaceChildren(line(['#', ...columns]));
        text('index-state', 'Searching…');
        text('no-results', '');
        text('report-error', '');
        try {
            await invoke('find_rows', { session, revision, query: search.value.trim(), options: tools.options() });
            if (version === revision && session === id)
                void check();
        }
        catch (e) {
            if (version === revision && session === id)
                fail(e);
        }
    }
    search.oninput = () => { clearTimeout(debounce); debounce = window.setTimeout(find, 180); };
    search.onkeydown = e => { if (e.key === 'Enter') {
        clearTimeout(debounce);
        void find();
    } };
    list.onwheel = e => {
        if (virtualRange() > maxPixels && !e.shiftKey && !e.ctrlKey && e.deltaY) {
            e.preventDefault();
            const factor = e.deltaMode === 1 ? rowHeight : e.deltaMode === 2 ? list.clientHeight : 1;
            list.scrollTop += e.deltaY * factor * scrollRange() / virtualRange();
        }
    };
    jump.onkeydown = e => { if (e.key === 'Enter' && jump.checkValidity()) {
        e.preventDefault();
        go(Number(jump.value) - 1);
    } };
    button('last').onclick = () => go(Math.max(0, total - 1));
    button('first').onclick = () => go(0);
    button('record-close').onclick = () => dialog('record').close();
    button('viewer-close').onclick = () => root.close();
    root.onkeydown = e => {
        if ((e.ctrlKey || e.metaKey) && e.key === 'f') {
            e.preventDefault();
            search.focus();
            search.select();
        }
    };
    root.onclose = () => {
        clearTimeout(pollTimer);
        clearTimeout(debounce);
        detailId++;
        if (session)
            void invoke('report_state', { session, close: true }).catch(() => { });
        session = 0;
        invalidate();
        text('record-text', '');
    };
    async function open(demo = false) {
        if (root.open)
            return;
        text('connection-error', '');
        try {
            const info = await invoke('open_report', { demo });
            if (!info)
                return;
            session = info.session;
            revision = 0;
            pageStart = 0;
            tools.reset();
            columns = [];
            schema = [];
            selected = [];
            button('columns').disabled = true;
            ready = false;
            search.disabled = true;
            text('file-name', info.name);
            text('file-size', (info.bytes / 1048576).toFixed(1) + ' MiB');
            search.value = '';
            jump.value = '';
            invalidate();
            updateCount(0);
            updatePager();
            text('index-state', 'Opening…');
            text('report-error', '');
            text('no-results', '');
            byId('head-row').replaceChildren();
            root.showModal();
            list.scrollTo(0, 0);
            void check();
        }
        catch (e) {
            text('connection-error', String(e));
        }
    }
    button('open-report').onclick = () => open();
    return { open };
})();
;
(() => {
    const call = (action, data = {}) => invoke('request', { action, data });
    const root = document.documentElement;
    try {
        root.dataset.theme = localStorage.getItem('vydra-gui-theme') || 'dark';
    }
    catch { }
    const theme = () => text('theme', root.dataset.theme === 'dark' ? 'Switch to light' : 'Switch to dark');
    theme();
    button('theme').onclick = () => {
        root.dataset.theme = root.dataset.theme === 'dark' ? 'light' : 'dark';
        try {
            localStorage.setItem('vydra-gui-theme', root.dataset.theme);
        }
        catch { }
        theme();
    };
    const list = byId('run-list'), details = dialog('run-details'), task = dialog('new-task');
    let offset = 0, selected = '', requestId = 0, creating = false;
    const label = (path) => path.split(/[\\/]/).filter(Boolean).at(-1) || '—';
    const status = (r) => r.status[0].toUpperCase() + r.status.slice(1);
    const summary = (r) => 'Demo · Simulation · Output: ' + label(r.output);
    const date = new Intl.DateTimeFormat('en-US', { dateStyle: 'medium', timeStyle: 'short' });
    function show(r) {
        selected = r.id;
        text('run-title', label(r.input));
        text('run-input', r.input);
        text('run-parameters', summary(r));
        text('run-date', date.format(new Date(r.created_at)));
        text('status-badge', status(r));
        text('status-text', r.stage);
        text('saved-output', 'Results folder: ' + r.output);
        text('checkpoint-status', 'Simulation only · no files accessed.');
        text('elapsed', 'Elapsed: ' + r.elapsed_seconds + 's');
        const progress = byId('progress');
        progress.hidden = r.status !== 'running';
        progress.max = 12;
        progress.value = r.elapsed_seconds;
        button('resume').hidden = !['cancelled', 'interrupted'].includes(r.status);
        button('cancel').hidden = !['running', 'queued'].includes(r.status);
        button('show-log').disabled = !r.started_timestamp;
        text('execution-log', [r.created_at, r.input, r.stage, 'No input or output files used.'].join('\n'));
    }
    function card(r) {
        const li = document.createElement('li');
        li.className = 'run';
        li.dataset.status = r.status;
        const open = document.createElement('button');
        open.className = 'run-summary';
        open.dataset.run = r.id;
        open.title = r.input + '\n' + r.output;
        open.innerHTML = '<strong></strong><span class="run-status"></span><span class="run-meta"></span><time class="run-time"></time>';
        const fields = [label(r.input), r.status === 'running' ? r.stage : status(r), summary(r), date.format(new Date(r.created_at))];
        fields.forEach((v, i) => open.children[i].textContent = v);
        open.onclick = () => { text('action-error', ''); show(r); details.showModal(); };
        li.append(open);
        if (r.status === 'running') {
            const progress = document.createElement('progress');
            progress.className = 'run-progress';
            progress.max = 12;
            progress.value = r.elapsed_seconds;
            li.append(progress);
        }
        if (r.report_path) {
            const report = document.createElement('button');
            const isHtml = r.report_path !== 'demo' && r.report_path.endsWith('.html');
            report.className = 'button quiet open-report';
            report.textContent = 'Report';
            report.title = isHtml ? 'Open scientific interactive report (informe.html)' : 'Open the sample table';
            report.onclick = () => isHtml ? void invoke('open_scientific_report', { path: r.report_path }) : viewer.open(true);
            li.append(report);
        }
        return li;
    }
    async function refresh() {
        const id = ++requestId;
        try {
            const page = await call('page', { offset, search: input('filter').value.trim() });
            if (id !== requestId)
                return;
            offset = page.offset;
            text('page', page.total ? (offset + 1) + '–' + (offset + page.rows.length) + ' / ' + page.total : '0 runs');
            button('prev').disabled = !offset;
            button('next').disabled = offset + page.rows.length >= page.total;
            byId('empty-runs').hidden = !!page.total;
            const old = Array.from(list.children);
            page.rows.forEach((r, i) => {
                const signature = r.id + '|' + r.stage;
                if (old[i]?.getAttribute('data-state') === signature)
                    return;
                const item = card(r);
                item.dataset.state = signature;
                if (old[i])
                    old[i].replaceWith(item);
                else
                    list.append(item);
            });
            old.slice(page.rows.length).forEach(node => node.remove());
            text('start', page.rows.some(r => ['running', 'queued'].includes(r.status)) ? 'Add to queue' : 'Start task');
            if (details.open) {
                const current = page.rows.find(r => r.id === selected) ?? await call('get', { id: selected });
                if (id === requestId && current.id === selected)
                    show(current);
            }
        }
        catch (e) {
            text('connection-error', String(e));
        }
    }
    button('prev').onclick = () => { offset = Math.max(0, offset - 50); void refresh(); };
    button('next').onclick = () => { offset += 50; void refresh(); };
    input('filter').oninput = () => { offset = 0; void refresh(); };
    window.addEventListener('lab-change', refresh);
    const closers = { 'details-close': 'run-details', 'task-close': 'new-task', 'advanced-close': 'advanced', 'log-close': 'log-dialog', 'faq-close': 'faq-dialog', 'close-browser': 'browser' };
    for (const [key, id] of Object.entries(closers))
        button(key).onclick = () => dialog(id).close();
    button('faq-open').onclick = () => dialog('faq-dialog').showModal();
    button('advanced-open').onclick = () => dialog('advanced').showModal();
    button('show-log').onclick = () => dialog('log-dialog').showModal();
    for (const action of ['resume', 'cancel']) {
        button(action).onclick = async () => {
            try {
                await call(action, { id: selected });
                await refresh();
            }
            catch (e) {
                text('action-error', String(e));
            }
        };
    }
    button('open-new-task').disabled = false;
    button('start').disabled = false;
    button('open-new-task').onclick = () => {
        input('source').value = '/demo/Example';
        input('output').value = '/demo/Output ' + new Date().toLocaleTimeString();
        text('form-error', '');
        task.showModal();
        input('source').focus();
    };
    byId('run-form').onsubmit = async (event) => {
        event.preventDefault();
        if (creating)
            return;
        creating = button('start').disabled = true;
        try {
            const chosenModel = byId('model').value || 'esm2-150m';
            const chosenDevice = byId('device').value || 'auto';
            await call('create', { input: input('source').value, output: input('output').value, device: chosenDevice, model: chosenModel, report: input('report').checked });
            task.close();
            offset = 0;
            input('filter').value = '';
            await refresh();
        }
        catch (e) {
            text('form-error', String(e));
        }
        finally {
            creating = button('start').disabled = false;
        }
    };
    const model = byId('model');
    model.replaceChildren(new Option('ESM-2 150M (recommended · default)', 'esm2-150m', true, true), new Option('ESM-2 35M (balanced)', 'esm2-35m'), new Option('ESM-2 8M (fastest)', 'esm2-8m'), new Option('ProstT5 (encoder fp16)', 'prostt5'), new Option('Demo · local simulation', 'demo'));
    text('model-note', 'Real FASTA paths run natively in Rust + ONNX Runtime + MMseqs2. Demo paths run local simulation.');
    for (const id of ['offline', 'batch'])
        input(id).disabled = true;
    byId('device').disabled = false;
    byId('advanced').querySelector('.hint').textContent = 'Native Rust + ONNX Runtime + MMseqs2 engine. Existing FASTA paths execute real inference.';
    text('check', 'Check engine');
    text('resume', 'Resume task');
    button('check').onclick = async () => {
        byId('check-log').hidden = false;
        try {
            await call('page');
            const st = await invoke('engine_status');
            text('check-log', 'Tauri IPC, SQLite and ' + String(st.engine || 'vydra-engine') + ' ready. CUDA: ' + (st.cuda_available ? 'available' : 'CPU only'));
        }
        catch (e) {
            text('check-log', String(e));
        }
    };
    let target = 'source';
    const isFile = () => target === 'source' && byId('mode').value === 'file';
    byId('mode').onchange = () => text('source-label', byId('mode').value === 'file' ? 'Demo file' : 'Input folder');
    function browse(path) {
        input('browser-path').value = path;
        const names = path === '/demo' ? ['Example', 'Archive', ...(isFile() ? ['Sample.fasta'] : [])] : [];
        byId('entries').replaceChildren(...names.map(name => {
            const b = document.createElement('button');
            b.textContent = name;
            b.onclick = () => {
                if (name.endsWith('.fasta')) {
                    input(target).value = path + '/' + name;
                    dialog('browser').close();
                }
                else
                    browse(path + '/' + name);
            };
            return b;
        }));
    }
    for (const key of ['source', 'output'])
        button('browse-' + key).onclick = () => {
            target = key;
            text('browser-title', 'Choose a demo label');
            byId('new-folder-label').hidden = target !== 'output';
            byId('choose-folder').hidden = isFile();
            input('new-folder').value = 'Output ' + Date.now();
            dialog('browser').showModal();
            browse('/demo');
        };
    button('go').onclick = () => browse(input('browser-path').value);
    button('up').onclick = button('home').onclick = () => browse('/demo');
    button('choose-folder').onclick = () => {
        input(target).value = input('browser-path').value + (target === 'output' ? '/' + input('new-folder').value : '');
        dialog('browser').close();
    };
    void refresh();
})();
