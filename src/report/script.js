'use strict';
// Draws the whole report from the JSON in #data. No libraries, no network.
// Labels come from the user, so text only ever enters the page as text nodes.
(() => {
// Characters that switch the text direction could garble the text around a label.
const DATA = JSON.parse(document.getElementById('data').textContent,
  (_, v) => typeof v === 'string' ? v.replace(/[\u202a-\u202e\u2066-\u2069]/g, '') : v);
const { caps, series: SERIES, segments: SEGMENTS } = DATA;
const COUNT = DATA.t.length;
const ALL_IO = caps.disk === 'all_io';

// ---------------------------------------------------------------- texts

const TEXT = {
  en: {
    locale: 'en-GB', code: 'EN', langName: 'English', language: 'Language',
    units: { KB: 'KB', MB: 'MB', GB: 'GB', TB: 'TB', perSecond: '/s' },
    h: 'h', min: 'min', s: 's',
    eyebrow: 'plux-bench · program load recording',
    noPrograms: 'No programs',
    programs: { one: 'program', other: 'programs' },
    marks: { one: 'mark', other: 'marks' },
    demo: 'Demo: generated data.',
    demoText: 'The numbers below are made up and do not describe any real program.',
    limited: caps.elevated ? 'Some counters were not available.' : 'Recorded without administrator rights.',
    limitedNet: 'Network use per program was not measured.',
    gaps: 'The network has gaps.', gapsText: 'Windows dropped a part of the network events. The samples concerned have no network per program, so its averages do not cover the whole time.',
    limitedDisk: 'Disk numbers per program include every read and write call, not only real disk traffic.',
    controls: 'What to show', stretch: 'Time stretch', shown: 'Programs shown', view: 'Chart layout',
    whole: 'Whole recording', beforeFirst: 'Before the first mark', mark: 'Mark',
    system: 'Whole system', own: 'plux-bench itself',
    together: 'Together', separately: 'Separately',
    compare: 'Side by side',
    compareText: 'Bar: average. Thin line: p95 (95% of the time the load was at or below it).',
    overTime: 'Over time',
    overText: 'Point at a chart to see every value at that moment; the arrow keys work too. Point at a program button above to bring its line out.',
    paused: (list, more) => `The recording was interrupted: ${list}${more ? ` and ${more} more` : ''}. The computer was probably asleep.`,
    pausedFor: time => `, ${time} of it paused`, pause: 'no data',
    dense: 'The recording has more samples than fit on the screen: the line is the average, the shaded band goes from the lowest to the highest value.',
    marksText: 'Moments marked during the recording. Choose one to zoom in to the stretch after it.',
    tables: 'Tables', tablesText: 'Average, p95 and maximum. A dash (—) means “not measured” or “not running”, never zero.', scroll: 'Scroll the tables sideways to see all columns.',
    stretches: 'Stretches between marks', openAll: 'Open all', closeAll: 'Close all',
    program: 'Program',
    avg: 'average', p95: 'p95', max: 'maximum',
    dataFor: p => `data for ${p} of the time`,
    noSamples: 'no samples in this stretch',
    notRunning: 'not running', notMeasured: 'not measured', noneShown: 'No program is selected above.', noData: 'nothing recorded here',
    noGpu: 'Not measured: Windows gave no GPU counters on this computer.',
    noNet: caps.elevated ? 'Not measured per program: Windows did not allow the network trace.' : 'Not measured per program: plux-bench was not run as administrator.',
    noCounter: 'Not measured: this counter was not available.',
    systemInstead: 'The line shows the whole system.',
    systemMem: 'The whole-system line is all RAM in use.',
    systemDisk: 'The whole-system line is real disk traffic, so it can be lower than a program.',
    systemRow: 'The disk numbers of the whole system are real disk traffic; those of the programs are all read and write calls.',
    ownTitle: 'What plux-bench itself used',
    ownOk: 'The recorder used at most 1% of the processor on average.',
    ownHigh: 'The recorder used more than 1% of the processor on average, so it may have affected the results. A longer interval makes it lighter.',
    cpuAvg: 'Processor, average', cpuMax: 'Processor, maximum', memMax: 'Memory, maximum', diskAvg: 'Disk writes, average', ioAvg: 'Writes, average',
    about: 'About this recording', computer: 'Computer',
    date: 'Date', duration: 'Duration', os: 'Windows', cpuName: 'Processor', cores: 'Cores / threads',
    gpuName: 'Graphics card', ram: 'Memory', driver: 'driver', tool: 'plux-bench version', interval: 'Sampling interval',
    counted: 'Which processes were counted', countedText: 'The number is the most copies seen at the same time.',
    neverRan: 'was not running during the recording',
    how: 'How it was measured',
    notes: () => [
      'plux-bench only reads Windows counters, the same kind Task Manager shows. It does not attach to the programs. The numbers of a program are the sum over all its processes, including child processes.',
      'Processor: 100% means that every logical processor of this computer is fully busy.' + (DATA.system.threads > 1 ? ` One fully busy thread is ${percent(100 / DATA.system.threads)} here.` : ''),
      caps.cpu === 'cycles'
        ? 'Processor time comes from the cycle counters of each process, which are precise even for very small loads.'
        : 'Processor time comes from the kernel and user time counters. Windows updates them in steps of about 16 ms, so loads close to zero are rough.',
      'Memory: private working set, the “Memory” column of Task Manager. Commit: memory reserved in RAM and the page file together. For the whole system, memory is all RAM in use.',
      caps.gpu
        ? 'Graphics card: the load of the busiest engine (3D, video encoding and so on), as in Task Manager, not the sum of all engines. Video memory: the Windows counter per program counts memory shared by several processes of a program more than once, and on Windows 10 it may keep growing without a real leak each time a program releases its video memory and takes it again. The whole-system line does not have this problem.'
        : 'Graphics card: Windows gave no GPU counters, so GPU load and video memory were not measured.',
      ALL_IO
        ? 'Reads and writes per program: every read and write call, including the file cache, pipes and devices. They are not comparable to the Disk column of Task Manager. This version of Windows does not count the real disk traffic of single programs. The whole-system row is real disk traffic.'
        : 'Disk: bytes that really went to or from a disk.',
      caps.app_network
        ? 'Network: bytes received and sent. Task Manager shows megabits: 1 MB/s is about 8.4 Mbps.'
        : (caps.elevated ? 'Windows did not allow the network trace' : 'Network per program needs administrator rights') + ', so only the whole system was measured. Task Manager shows megabits: 1 MB/s is about 8.4 Mbps.',
      'p95: 95% of the samples are not above this value. It shows the usual peak load and ignores rare spikes. The maximum is the highest single sample.',
      'Averages cover only the time when the program was running. 1 KB = 1024 bytes.',
      'The CSV file saved with this report has every sample.',
    ],
    metrics: {
      cpu: ['Processor', 'of the whole computer'], gpu: ['Graphics card', 'its busiest part'],
      mem: ['Memory', 'as in Task Manager'], commit: ['Committed memory', 'RAM and page file'],
      vram: ['Video memory', 'dedicated'], processes: ['Processes', 'count'],
      disk_read: ALL_IO ? ['Reads, all I/O', 'not only disk'] : ['Disk: read', ''],
      disk_write: ALL_IO ? ['Writes, all I/O', 'not only disk'] : ['Disk: write', ''],
      net_recv: ['Network: received', ''], net_send: ['Network: sent', ''],
      disk: ALL_IO ? ['Reads and writes, all I/O', 'not only disk'] : ['Disk', 'read + write'],
      net: ['Network', 'received + sent'],
    },
    groups: { cpu: 'Processor', gpu: 'Graphics', mem: 'Memory', vram: 'Video memory', disk: ALL_IO ? 'All I/O, not only disk' : 'Disk', net: 'Network', processes: 'Processes' },
    columns: { mem: 'in use', commit: 'commit', vram: 'dedicated', vram_shared: 'shared', disk_read: 'read', disk_write: 'write', net_recv: 'received', net_send: 'sent' },
  },
  uk: {
    locale: 'uk-UA', code: 'УКР', langName: 'Українська', language: 'Мова',
    units: { KB: 'КБ', MB: 'МБ', GB: 'ГБ', TB: 'ТБ', perSecond: '/с' },
    h: 'год', min: 'хв', s: 'с',
    eyebrow: 'plux-bench · запис навантаження програм',
    noPrograms: 'Немає програм',
    programs: { one: 'програма', few: 'програми', many: 'програм', other: 'програми' },
    marks: { one: 'мітка', few: 'мітки', many: 'міток', other: 'мітки' },
    demo: 'Демо: згенеровані дані.',
    demoText: 'Числа нижче вигадані й не описують жодну справжню програму.',
    limited: caps.elevated ? 'Частина лічильників була недоступна.' : 'Записано без прав адміністратора.',
    limitedNet: 'Мережу окремих програм не виміряно.',
    gaps: 'У мережі є пропуски.', gapsText: 'Windows загубила частину подій мережі. У цих вимірах немає мережі окремих програм, тож середні значення охоплюють не весь час.',
    limitedDisk: 'Числа диска для програм містять усі операції читання й запису, а не лише справжній обмін з диском.',
    controls: 'Що показувати', stretch: 'Відрізок часу', shown: 'Показані програми', view: 'Вигляд графіків',
    whole: 'Увесь запис', beforeFirst: 'До першої мітки', mark: 'Мітка',
    system: 'Уся система', own: 'Сам plux-bench',
    together: 'Разом', separately: 'Окремо',
    compare: 'Порівняння програм',
    compareText: 'Смуга — середнє. Тонка риска — p95 (95% часу навантаження було не вищим).',
    overTime: 'Графіки за часом',
    overText: 'Наведи на графік, щоб побачити всі значення в цю мить; працюють і клавіші зі стрілками. Наведи на кнопку програми вгорі, щоб виділити її лінію.',
    paused: (list, more) => `Запис переривався: ${list}${more ? ` і ще ${more}` : ''}. Імовірно, комп’ютер спав.`,
    pausedFor: time => `, з них ${time} — пауза`, pause: 'немає даних',
    dense: 'Вимірів більше, ніж вміщає екран: лінія — середнє, зафарбована смуга — від найменшого до найбільшого значення.',
    marksText: 'Моменти, позначені під час запису. Вибери мітку, щоб наблизити відрізок після неї.',
    tables: 'Таблиці', tablesText: 'Середнє, p95 і максимум. Риска (—) означає «не виміряно» або «не запущено», а не нуль.', scroll: 'Гортай таблиці вбік, щоб побачити всі стовпці.',
    stretches: 'Відрізки між мітками', openAll: 'Відкрити всі', closeAll: 'Закрити всі',
    program: 'Програма',
    avg: 'середнє', p95: 'p95', max: 'максимум',
    dataFor: p => `дані за ${p} часу`,
    noSamples: 'на цьому відрізку немає вимірів',
    notRunning: 'не запущено', notMeasured: 'не виміряно', noneShown: 'Угорі не вибрано жодної програми.', noData: 'тут немає записаних даних',
    noGpu: 'Не виміряно: Windows не надала лічильників відеокарти на цьому комп’ютері.',
    noNet: caps.elevated ? 'Для окремих програм не виміряно: Windows не дозволила відстежувати мережу.' : 'Для окремих програм не виміряно: plux-bench запущено без прав адміністратора.',
    noCounter: 'Не виміряно: цей лічильник був недоступний.',
    systemInstead: 'Лінія показує всю систему.',
    systemMem: 'Лінія всієї системи — уся зайнята оперативна пам’ять.',
    systemDisk: 'Лінія всієї системи — справжній обмін з диском, тому вона може бути нижчою за програму.',
    systemRow: 'Числа диска для всієї системи — справжній обмін з диском, а для програм — усі операції читання й запису.',
    ownTitle: 'Скільки спожив сам plux-bench',
    ownOk: 'У середньому запис забирав не більше 1% процесора.',
    ownHigh: 'У середньому запис забирав понад 1% процесора, тож міг вплинути на результати. Довший інтервал зменшить навантаження.',
    cpuAvg: 'Процесор, середнє', cpuMax: 'Процесор, максимум', memMax: 'Пам’ять, максимум', diskAvg: 'Запис на диск, середнє', ioAvg: 'Операції запису, середнє',
    about: 'Про цей запис', computer: 'Комп’ютер',
    date: 'Дата', duration: 'Тривалість', os: 'Windows', cpuName: 'Процесор', cores: 'Ядра / потоки',
    gpuName: 'Відеокарта', ram: 'Пам’ять', driver: 'драйвер', tool: 'Версія plux-bench', interval: 'Інтервал вимірів',
    counted: 'Які процеси враховано', countedText: 'Число — найбільша кількість копій, запущених одночасно.',
    neverRan: 'під час запису не було запущено',
    how: 'Як це виміряно',
    notes: () => [
      'plux-bench лише читає лічильники Windows, такі самі, як показує Диспетчер завдань. До програм він не під’єднується. Числа програми — це сума за всіма її процесами, разом із дочірніми.',
      'Процесор: 100% означає, що всі логічні процесори цього комп’ютера повністю зайняті.' + (DATA.system.threads > 1 ? ` Один повністю зайнятий потік — це тут ${percent(100 / DATA.system.threads)}.` : ''),
      caps.cpu === 'cycles'
        ? 'Час процесора взято з лічильників тактів кожного процесу: вони точні навіть для дуже малого навантаження.'
        : 'Час процесора взято з лічильників часу ядра й користувача. Windows оновлює їх кроками приблизно по 16 мс, тому значення біля нуля неточні.',
      'Пам’ять: приватний робочий набір, стовпець «Пам’ять» у Диспетчері завдань. Commit (виділена): пам’ять, зарезервована в ОЗП і файлі підкачки разом. Для всієї системи пам’ять — це вся зайнята ОЗП.',
      caps.gpu
        ? 'Відеокарта: навантаження найбільш зайнятого блока (3D, кодування відео тощо), як у Диспетчері завдань, а не сума всіх блоків. Відеопам’ять: лічильник Windows для програм рахує пам’ять, спільну для кількох процесів програми, кілька разів, а у Windows 10 ще й може зростати без справжнього витоку, щоразу коли програма звільняє відеопам’ять і бере її знову. Лінія всієї системи цієї вади не має.'
        : 'Відеокарта: Windows не надала лічильників, тому навантаження відеокарти й відеопам’ять не виміряно.',
      ALL_IO
        ? 'Читання й запис програм: усі операції, зокрема з кешем файлів, каналами та пристроями. Їх не можна порівнювати зі стовпцем «Диск» у Диспетчері завдань. Ця версія Windows не рахує справжній обмін з диском для окремих програм. Рядок усієї системи — справжній обмін з диском.'
        : 'Диск: байти, які справді записано на диск або прочитано з нього.',
      caps.app_network
        ? 'Мережа: прийняті й надіслані байти. Диспетчер завдань показує мегабіти: 1 МБ/с — це приблизно 8,4 Мбіт/с.'
        : (caps.elevated ? 'Windows не дозволила відстежувати мережу окремих програм' : 'Мережу окремих програм можна виміряти лише з правами адміністратора') + ', тому виміряно тільки всю систему. Диспетчер завдань показує мегабіти: 1 МБ/с — це приблизно 8,4 Мбіт/с.',
      'p95: 95% вимірів не вищі за це значення. Воно показує звичайне пікове навантаження без рідкісних сплесків. Максимум — найвищий окремий вимір.',
      'Середнє враховує лише час, коли програма працювала. 1 КБ = 1024 байти.',
      'У файлі CSV, збереженому разом зі звітом, є кожен вимір.',
    ],
    metrics: {
      cpu: ['Процесор', 'від усього комп’ютера'], gpu: ['Відеокарта', 'найзавантаженіша частина'],
      mem: ['Пам’ять', 'як у Диспетчері завдань'], commit: ['Виділена пам’ять (commit)', 'ОЗП і файл підкачки'],
      vram: ['Відеопам’ять', 'власна пам’ять відеокарти'], processes: ['Процеси', 'кількість'],
      disk_read: ALL_IO ? ['Читання, усі операції', 'не лише диск'] : ['Диск: читання', ''],
      disk_write: ALL_IO ? ['Запис, усі операції', 'не лише диск'] : ['Диск: запис', ''],
      net_recv: ['Мережа: прийнято', ''], net_send: ['Мережа: надіслано', ''],
      disk: ALL_IO ? ['Читання й запис, усі операції', 'не лише диск'] : ['Диск', 'читання + запис'],
      net: ['Мережа', 'прийнято + надіслано'],
    },
    groups: { cpu: 'Процесор', gpu: 'Відеокарта', mem: 'Пам’ять', vram: 'Відеопам’ять', disk: ALL_IO ? 'Усі операції, не лише диск' : 'Диск', net: 'Мережа', processes: 'Процеси' },
    columns: { mem: 'зайнята', commit: 'commit', vram: 'власна', vram_shared: 'спільна', disk_read: 'читання', disk_write: 'запис', net_recv: 'прийнято', net_send: 'надіслано' },
  },
};

// ---------------------------------------------------------------- state

const state = {
  lang: TEXT[DATA.lang] ? DATA.lang : 'en',
  segment: -1, // index in SEGMENTS, -1 = the whole recording
  hidden: new Set(), // indices of programs switched off
  system: false,
  separate: false,
  open: new Set(SEGMENTS.length <= 6 ? SEGMENTS.keys() : []), // unfolded tables
  print: false,
};
let T = TEXT[state.lang];

const UNIT = {
  cpu: 'percent', gpu: 'percent', mem: 'bytes', commit: 'bytes', vram: 'bytes', vram_shared: 'bytes',
  disk_read: 'rate', disk_write: 'rate', net_recv: 'rate', net_send: 'rate', processes: 'count',
};
const CHARTS = ['cpu', 'gpu', 'mem', 'commit', 'vram', 'processes', 'disk_read', 'disk_write', 'net_recv', 'net_send'];
const COMPARE = { cpu: ['cpu'], mem: ['mem'], gpu: ['gpu'], vram: ['vram'], disk: ['disk_read', 'disk_write'], net: ['net_recv', 'net_send'] };
const COLUMNS = { cpu: ['cpu'], gpu: ['gpu'], mem: ['mem', 'commit'], vram: ['vram', 'vram_shared'], disk: ['disk_read', 'disk_write'], net: ['net_recv', 'net_send'], processes: ['processes'] };

// Everything that is measured. `stat` picks its part of a statistics block.
const APPS = DATA.apps.map((app, i) => ({
  name: app.label, images: app.images, index: i, series: SERIES.apps[i],
  color: `var(--series-${i % 8 + 1})`, stat: st => st.apps[i],
}));
const SYSTEM = { get name() { return T.system; }, series: SERIES.system, color: 'var(--system)', stat: st => st.system };
const OWN = { get name() { return T.own; }, series: SERIES.own, stat: st => st.own };

const shownApps = () => APPS.filter(a => !state.hidden.has(a.index));

/** The selected stretch: `{start, end, label, stats}`. */
const current = () => SEGMENTS[state.segment] || { start: 0, end: DATA.duration, stats: DATA.stats };
// Marks are numbered 1, 2, ...; a stretch has the number of the mark that opens it.
const markNumber = i => i + 1 - (SEGMENTS[0] && SEGMENTS[0].label === null ? 1 : 0);
const markLabel = (label, number) => label.trim() || `${T.mark} ${number}`;
function segmentName(i) {
  if (i < 0) return T.whole;
  const { label } = SEGMENTS[i];
  return label === null ? T.beforeFirst : `${markNumber(i)}. ${markLabel(label, markNumber(i))}`;
}
const range = s => `${clock(s.start)}–${clock(s.end)}`;

// ---------------------------------------------------------------- numbers

const formatters = new Map();
function num(v, digits = 0, fixed = true) {
  const key = `${T.locale}/${digits}/${fixed}`;
  if (!formatters.has(key)) {
    formatters.set(key, new Intl.NumberFormat(T.locale, { maximumFractionDigits: digits, minimumFractionDigits: fixed ? digits : 0 }));
  }
  return formatters.get(key).format(v);
}

const SCALE = [['TB', 2 ** 40], ['GB', 2 ** 30], ['MB', 2 ** 20], ['KB', 2 ** 10]];
const byteUnit = v => SCALE.find(([, size]) => v >= size) || SCALE[3];

function percent(v) {
  if (v > 0 && v < 0.005) return `<${num(0.01, 2)}%`;
  return `${v === 0 || v >= 99.95 ? num(v) : num(v, v < 0.995 ? 2 : 1)}%`;
}
function bytes(v, suffix = '') {
  const [unit, size] = byteUnit(v);
  const x = v / size;
  const label = `\u00a0${T.units[unit]}${suffix}`;
  if (v > 0 && x < 0.05) return `<${num(0.1, 1)}${label}`;
  return num(x, v === 0 ? 0 : size >= 2 ** 30 && x < 10 ? 2 : x < 10 || size >= 2 ** 30 ? 1 : 0) + label;
}
const FORMAT = {
  percent, bytes, rate: v => bytes(v, T.units.perSecond), count: v => num(v, 1, false),
};
const show = (metric, v) => v == null ? '—' : FORMAT[UNIT[metric]](v);

/** 75 -> "1:15", 3675 -> "1:01:15" */
function clock(t, digits = 0) {
  const f = 10 ** digits;
  const n = Math.round(t * f) / f;
  const h = Math.floor(n / 3600), m = Math.floor(n / 60) % 60;
  const s = (n % 60).toFixed(digits).padStart(digits ? digits + 3 : 2, '0');
  return h ? `${h}:${String(m).padStart(2, '0')}:${s}` : `${m}:${s}`;
}
function duration(t) {
  const n = Math.round(t);
  const parts = [[Math.floor(n / 3600), T.h], [Math.floor(n / 60) % 60, T.min], [n % 60, T.s]].filter(p => p[0]);
  return parts.map(([v, unit]) => `${v}\u00a0${unit}`).join(' ') || `0\u00a0${T.s}`;
}
/** "2026-01-31 18:05:00 +02:00", shown in the time zone of the recording. */
function startDate() {
  const m = /^(\d+)-(\d+)-(\d+) (\d+):(\d+)(?::\d+)? ?(.*)$/.exec(DATA.started);
  if (!m) return DATA.started;
  const day = new Date(Date.UTC(+m[1], m[2] - 1, +m[3]));
  const text = day.toLocaleDateString(T.locale, { timeZone: 'UTC', day: 'numeric', month: 'long', year: 'numeric' });
  return `${text}, ${m[4]}:${m[5]}${m[6] ? ` (UTC${m[6].replace('-', '−')})` : ''}`;
}
const plural = (n, forms) => `${num(n)} ${forms[new Intl.PluralRules(T.locale).select(n)] || forms.other}`;

// A sample describes (t - dt, t]; it is drawn at, and belongs to the stretch
// around, the middle of that interval. The precomputed statistics do the same.
const MID = Float64Array.from(DATA.t, (t, i) => t - DATA.dt[i] / 2);
// A pause (for example a sleeping computer) breaks the lines.
const BREAK = Uint8Array.from(DATA.t, (t, i) => i > 0 && t - DATA.t[i - 1] > 3 * DATA.dt[i] ? 1 : 0);
const PAUSES = [...BREAK.keys()].filter(i => BREAK[i]).map(i => ({ start: DATA.t[i - 1], end: DATA.t[i] - DATA.dt[i] }));

/** First index in the sorted `list` whose value is not below `x`. */
function lowerBound(list, x) {
  let lo = 0, hi = list.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (list[mid] < x) lo = mid + 1; else hi = mid;
  }
  return lo;
}
const sampleRange = s => [lowerBound(MID, s.start), lowerBound(MID, s.end)];
const currentRange = () => state.segment < 0 ? [0, COUNT] : sampleRange(current());

// The process count is 0 while a program is not running. Its statistics must cover
// the running time only, like those of all other metrics, so they are redone here.
for (const [stats, from, to] of [[DATA.stats, 0, COUNT], ...SEGMENTS.map(sg => [sg.stats, ...sampleRange(sg)])]) {
  for (const app of APPS) {
    const counts = app.series.processes;
    app.stat(stats).processes = counts && summary(i => counts[i] || null, from, to);
  }
}

const sums = new Map();
/** Statistics of one metric, or of the sum of two (read + write) computed the same way as in the tool. */
function statOf(who, keys) {
  if (keys.length === 1) return who.stat(current().stats)[keys[0]];
  const id = `${who.index}/${keys}/${state.segment}`;
  if (!sums.has(id)) {
    const [a, b] = keys.map(k => who.series[k]);
    sums.set(id, a && b && summary(i => a[i] === null || b[i] === null ? null : a[i] + b[i], ...currentRange()));
  }
  return sums.get(id);
}
/** The same statistics as in stats.rs, over `value(i)` of the samples from..to; null = not measured. */
function summary(value, from, to) {
  const values = [];
  let weighted = 0, weight = 0;
  for (let i = from; i < to; i++) {
    const v = value(i);
    if (v === null) continue;
    values.push(v);
    weighted += v * DATA.dt[i];
    weight += DATA.dt[i];
  }
  if (!weight) return null;
  values.sort((x, y) => x - y);
  return { avg: weighted / weight, max: values[values.length - 1], p95: values[Math.ceil(values.length * 0.95) - 1], n: values.length };
}

/** What to say instead of a value of `who` that is missing in the samples from..to. */
function absent(who, [from, to] = currentRange()) {
  if (from >= to) return T.noSamples;
  const counts = who.series.processes;
  for (let i = from; i < to; i++) if (who === SYSTEM || counts && counts[i] > 0) return T.notMeasured;
  return T.notRunning;
}
const sentence = text => `${text[0].toUpperCase()}${text.slice(1)}.`;
/** Why none of the shown programs has a value of a metric. */
function reason(metric) {
  if (/^net/.test(metric) && !caps.app_network) return T.noNet;
  if (/^(gpu|vram)/.test(metric) && !caps.gpu) return T.noGpu;
  const why = shownApps().map(app => absent(app));
  if (!why.length) return T.noneShown;
  return why.includes(T.notMeasured) ? T.noCounter : sentence(why[0]);
}

// ---------------------------------------------------------------- page elements

/** Creates an element: attributes, `on...` handlers, then children (strings become text). */
function build(node, attrs, children) {
  for (const [key, value] of Object.entries(attrs || {})) {
    if (value === undefined || value === null || value === false) continue;
    if (key === 'color') node.style.setProperty('--c', value);
    else if (key.startsWith('on')) node.addEventListener(key.slice(2), value);
    else node.setAttribute(key, value === true ? '' : value);
  }
  node.append(...children.flat(Infinity).filter(c => c !== null && c !== undefined && c !== false));
  return node;
}
const h = (tag, attrs, ...children) => build(document.createElement(tag), attrs, children);
const s = (tag, attrs, ...children) => build(document.createElementNS('http://www.w3.org/2000/svg', tag), attrs, children);
const key = who => h('span', { class: 'key', color: who.color });
const nameTag = who => h('span', { class: 'name', title: who.name }, who.name);
const metricTitle = m => [T.metrics[m][0], T.metrics[m][1] && h('span', { class: 'sub' }, ` ${T.metrics[m][1]}`)];
const sectionHead = (title, ...lines) => h('div', { class: 'section-head' },
  h('h2', {}, title), lines.filter(Boolean).map(l => h('p', { class: 'sub' }, l)));
const notice = (kind, title, text) => h('div', { class: `notice ${kind}`, role: 'note' },
  h('span', { class: 'badge', 'aria-hidden': 'true' }, kind.includes('warn') ? '!' : 'i'),
  h('p', {}, h('b', {}, title), ` ${text}`));

function header() {
  const fact = (value, name) => h('span', {}, h('b', {}, value), name && ` ${name}`);
  const counted = (n, forms) => fact(num(n), plural(n, forms).replace(/^\S+ /, ''));
  const language = h('div', { class: 'switch', role: 'group', 'aria-label': T.language },
    Object.entries(TEXT).reverse().map(([code, text]) => h('button', {
      type: 'button', lang: code, title: text.langName, 'aria-pressed': String(state.lang === code), 'data-lang': code,
      onclick: () => {
        state.lang = code;
        render();
        document.querySelector(`[data-lang=${code}]`).focus();
      },
    }, text.code)));
  const paused = PAUSES.reduce((sum, p) => sum + p.end - p.start, 0);
  const limits = [!caps.app_network && T.limitedNet, ALL_IO && T.limitedDisk].filter(Boolean);
  return [
    h('header', {},
      h('div', {},
        h('p', { class: 'eyebrow' }, T.eyebrow),
        h('h1', {}, APPS.map(a => a.name).join(', ') || T.noPrograms),
        h('p', { class: 'facts' }, h('span', {}, startDate()), h('span', {}, h('b', {}, duration(DATA.duration)), paused > 0 && T.pausedFor(duration(paused))),
          counted(APPS.length, T.programs), DATA.marks.length > 0 && counted(DATA.marks.length, T.marks))),
      language),
    DATA.simulated && notice('warn demo', T.demo, T.demoText),
    limits.length > 0 && notice('info', T.limited, limits.join(' ')),
    caps.network_gaps && notice('info', T.gaps, T.gapsText),
  ];
}

/** The one row of filters; it also serves as the legend of all charts. */
function controls() {
  const select = h('select', { id: 'stretch', 'aria-label': T.stretch, title: T.stretch, onchange: e => choose(+e.target.value) },
    [-1, ...SEGMENTS.keys()].map(i => h('option', { value: i, selected: i === state.segment },
      `${segmentName(i)} · ${i < 0 ? clock(DATA.duration) : range(SEGMENTS[i])}`)));
  const chip = (who, on, toggle) => h('button', {
    type: 'button', class: who === SYSTEM ? 'chip system' : 'chip', 'aria-pressed': String(on), title: who.name,
    onclick: e => { e.currentTarget.setAttribute('aria-pressed', String(toggle())); update(); },
    onpointerenter: e => { if (e.pointerType !== 'touch') emphasize(who); }, onpointerleave: () => emphasize(null),
    onfocus: e => { if (e.currentTarget.matches(':focus-visible')) emphasize(who); }, onblur: () => emphasize(null),
  }, key(who), h('span', { class: 'name' }, who.name));
  const layout = (separate, text) => h('button', {
    type: 'button', 'aria-pressed': String(state.separate === separate),
    onclick: e => {
      state.separate = separate;
      for (const b of e.currentTarget.parentNode.children) b.setAttribute('aria-pressed', String(b === e.currentTarget));
      update();
    },
  }, text);
  return h('div', { class: 'controls', role: 'group', 'aria-label': T.controls },
    select,
    h('div', { class: 'chips', role: 'group', 'aria-label': T.shown },
      APPS.map(app => chip(app, !state.hidden.has(app.index), () => {
        if (!state.hidden.delete(app.index)) state.hidden.add(app.index);
        return !state.hidden.has(app.index);
      })),
      chip(SYSTEM, state.system, () => (state.system = !state.system))),
    h('div', { class: 'switch', role: 'group', 'aria-label': T.view }, layout(false, T.together), layout(true, T.separately)));
}

/** Selects a time stretch. */
function choose(i) {
  state.segment = i;
  document.getElementById('stretch').value = i;
  update();
}

// ---------------------------------------------------------------- side by side

function compare() {
  const cards = Object.entries(COMPARE).map(([metric, keys]) => {
    const rows = shownApps().map(app => [app, statOf(app, keys)]);
    const card = h('div', { class: 'card' }, h('h3', {}, metricTitle(metric)));
    if (!rows.some(([, st]) => st)) {
      card.append(h('p', { class: 'empty' }, reason(metric)));
      const all = statOf(SYSTEM, keys);
      if (all && reason(metric) === T.noNet) card.append(h('p', {}, `${T.system}, ${T.avg}: `, h('b', {}, show(keys[0], all.avg))));
      return card;
    }
    const top = Math.max(...rows.map(([, st]) => st ? Math.max(st.p95, st.avg) : 0)) || 1;
    const at = v => `${v / top * 97}%`; // the tick keeps clear of the number
    card.append(h('div', { class: 'bars', role: 'list' }, rows.map(([app, st]) => {
      if (!st) return h('div', { class: 'bar off', role: 'listitem' }, nameTag(app), h('span', {}, absent(app)));
      const text = ['avg', 'p95', 'max'].map(k => `${T[k]} ${show(keys[0], st[k])}`).join(', ');
      const tip = e => showTip(e, h('p', {}, app.name), tipRows(['avg', 'p95', 'max'].map(k => [null, show(keys[0], st[k]), T[k]])));
      const bar = h('div', {
        class: 'bar', role: 'listitem', tabindex: 0, 'aria-label': `${app.name}: ${text}`, color: app.color,
        onpointermove: tip, onpointerleave: hideTip, onfocus: tip, onblur: hideTip,
      }, nameTag(app), h('span', { class: 'track' }, h('span', { class: 'fill' }), h('span', { class: 'tick' })), h('b', {}, show(keys[0], st.avg)));
      bar.querySelector('.fill').style.width = at(st.avg);
      bar.querySelector('.tick').style.left = at(st.p95);
      return bar;
    })));
    return card;
  });
  return h('section', {}, sectionHead(`${T.compare}${stretchSuffix()}`, T.compareText), h('div', { class: 'compare' }, cards));
}
const stretchSuffix = () => state.segment < 0 ? '' : ` · ${segmentName(state.segment)}, ${range(current())}`;

// ---------------------------------------------------------------- time charts

const PAD = { left: 62, right: 14, top: 22, bottom: 22 };
const ruler = document.createElement('canvas').getContext('2d');
const textWidth = text => {
  ruler.font = '11px system-ui, -apple-system, "Segoe UI", sans-serif';
  return ruler.measureText(text).width;
};
function shorten(text, width) {
  if (textWidth(text) <= width) return text;
  let lo = 0, hi = text.length;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (textWidth(`${text.slice(0, mid)}…`) <= width) lo = mid; else hi = mid - 1;
  }
  return `${text.slice(0, lo).trimEnd()}…`;
}

/** Round axis steps: `{top, step, label(v)}`, in the units of the largest value. */
function axis(metric, max) {
  const unit = UNIT[metric];
  // The next unit already from 800 on: the top label would be 1,000 of this one.
  const [name, size] = unit === 'bytes' || unit === 'rate' ? byteUnit(max * 1.28) : ['', 1];
  const least = size > 2 ** 10 ? 0 : unit === 'rate' || unit === 'count' ? 4 : 1; // keeps noise near zero small
  const high = Math.max(max / size, least);
  const raw = high / 4, power = 10 ** Math.floor(Math.log10(raw));
  let step = [1, 2, 2.5, 5, 10].find(k => k * power >= raw * 0.999) * power;
  if (unit === 'count') step = Math.ceil(step);
  let top = Math.ceil(high / step - 1e-9) * step;
  if (unit === 'percent' && high <= 100) top = Math.min(top, 100);
  const digits = [0, 1, 2, 3].find(d => Math.abs(step * 10 ** d - Math.round(step * 10 ** d)) < 1e-6) ?? 3;
  const suffix = name && `\u00a0${T.units[name]}${unit === 'rate' ? T.units.perSecond : ''}`;
  return {
    top: top * size, step: step * size,
    label: v => v === 0 && name ? '0' : `${num(v / size, digits)}${unit === 'percent' ? '%' : suffix}`,
  };
}

const TIME_STEPS = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14400, 28800, 86400];

/**
 * What all charts share: the time window, the pixel width, and the samples
 * joined into groups when there are more than two per pixel. `starts` has one
 * extra item, the end of the last group.
 */
function makeView(width) {
  const { start, end } = current();
  const [from, to] = currentRange();
  const plot = Math.max(60, width - PAD.left - PAD.right);
  const size = to - from > 2 * plot ? Math.ceil((to - from) / plot) : 1;
  const starts = [], mids = [];
  for (let i = from; i < to;) {
    let n = i + 1;
    while (n < to && n - i < size && !BREAK[n]) n++;
    starts.push(i);
    mids.push((MID[i] + MID[n - 1]) / 2);
    i = n;
  }
  starts.push(to);
  const x1 = Math.max(end, start + DATA.interval);
  const x = t => PAD.left + (t - start) / (x1 - start) * plot;
  return { width, plot, from, to, size, starts, mids, x, time: px => start + (px - PAD.left) / plot * (x1 - start), start, end: x1 };
}

/** Average, minimum and maximum of a series in group `g`; null when nothing was measured. */
function groupValue(view, data, g) {
  let sum = 0, n = 0, min = Infinity, max = -Infinity;
  for (let i = view.starts[g]; i < view.starts[g + 1]; i++) {
    const v = data[i];
    if (v === null) continue;
    sum += v; n++;
    if (v < min) min = v;
    if (v > max) max = v;
  }
  return n ? { avg: sum / n, min, max } : null;
}

/**
 * How many pixels to move a value up. Equal process counts are common, and the
 * lines would hide each other: each further one is drawn just above the last.
 */
function lift(metric, who, w, g, v) {
  if (metric !== 'processes') return 0;
  return 2.5 * who.slice(0, who.indexOf(w)).filter(o => groupValue(view, o.series[metric], g)?.avg === v.avg).length;
}

/** Path data: the line, lone samples as dots and, for joined samples, the band from minimum to maximum. */
function paths(view, data, y, lifted) {
  let line = '', dots = '', band = '', run = [];
  let upper = [], lower = [];
  const close = () => {
    if (run.length === 1) dots += `M${run[0]}h0`; // round line ends turn it into a dot
    else if (run.length) line += `M${run.join('L')}`;
    if (upper.length) band += `M${upper.join('L')}L${lower.reverse().join('L')}Z`;
    run = []; upper = []; lower = [];
  };
  for (let g = 0; g < view.mids.length; g++) {
    const v = groupValue(view, data, g);
    if (!v || BREAK[view.starts[g]]) close();
    if (!v) continue;
    const px = view.x(view.mids[g]).toFixed(1);
    run.push(`${px} ${(y(v.avg) - lifted(g, v)).toFixed(1)}`);
    if (view.size > 1) {
      upper.push(`${px} ${y(v.max).toFixed(1)}`);
      lower.push(`${px} ${y(v.min).toFixed(1)}`);
    }
  }
  close();
  return { line, dots, band };
}

/**
 * Mark lines. Next to each one its number and its label: on the right, or on the
 * left if it only fits there. Without room for a readable part, only the number.
 */
function drawMarks(view, bottom) {
  // A mark set after the last sample still belongs to the end of the recording.
  const marks = DATA.marks.map((m, i) => ({ t: Math.min(m.t, DATA.duration), number: String(i + 1), label: markLabel(m.label, i + 1) }))
    .filter(m => m.t >= view.start && m.t <= view.end)
    .map(m => ({ ...m, x: view.x(m.t) }));
  let taken = PAD.left - 10; // right end of the previous label; keeps clear of the axis
  return marks.map((m, i) => {
    const next = i + 1 < marks.length ? marks[i + 1].x : view.width;
    const width = textWidth(m.number) + 2, full = textWidth(m.label);
    const right = m.x >= taken ? next - m.x - 12 - width : 0;
    const left = m.x - taken - 14 - width;
    const onLeft = right < full && (left >= full || right < 34);
    const room = onLeft ? left : right;
    if (room >= 34) {
      const label = shorten(m.label, room);
      taken = onLeft ? m.x + 2 : m.x + 8 + width + textWidth(label);
      return [s('line', { class: 'markline', x1: m.x, x2: m.x, y1: 5, y2: bottom }),
        s('text', { x: onLeft ? m.x - 4 : m.x + 4, y: 14, 'text-anchor': onLeft ? 'end' : 'start' }, s('tspan', { class: 'no' }, m.number), ` ${label}`)];
    }
    const fits = m.x - width / 2 - 1 >= taken;
    if (fits) taken = m.x + width / 2 + 1;
    return [s('line', { class: 'markline', x1: m.x, x2: m.x, y1: PAD.top - 4, y2: bottom }),
      fits && s('text', { class: 'no', x: m.x, y: 14, 'text-anchor': 'middle' }, m.number)];
  });
}

/** Shades the time without samples, so that a blank does not look like a mistake. */
function drawPauses(view, bottom) {
  return PAUSES.filter(p => p.end > view.start && p.start < view.end).map(p => {
    const x1 = view.x(Math.max(p.start, view.start)), x2 = view.x(Math.min(p.end, view.end));
    return [s('rect', { class: 'pause', x: x1, y: PAD.top, width: x2 - x1, height: bottom - PAD.top }),
      x2 - x1 > textWidth(T.pause) + 12 && s('text', { x: (x1 + x2) / 2, y: bottom - 7, 'text-anchor': 'middle' }, T.pause)];
  });
}

let charts = []; // the charts on the page, for the shared crosshair
let view = null;

/** One chart of `metric` with a line for each of `who`; `max` is the shared top value. */
function chart(metric, who, max, height, head) {
  const bottom = PAD.top + height, scale = axis(metric, max);
  const y = v => bottom - v / scale.top * height;
  const svg = s('svg', {
    viewBox: `0 0 ${view.width} ${bottom + PAD.bottom}`, tabindex: 0, role: 'img',
    class: view.size > 1 ? 'dense' : undefined,
    'aria-label': [`${T.metrics[metric].filter(Boolean).join(', ')}, ${range(current())}.`, ...who.map(w => {
      const st = w.stat(current().stats)[metric];
      return `${w.name}: ${st ? `${T.avg} ${show(metric, st.avg)}, ${T.max} ${show(metric, st.max)}` : absent(w)}.`;
    })].join(' '),
  });
  svg.append(...drawPauses(view, bottom).flat().filter(Boolean));
  for (let v = 0; v <= scale.top * 1.0001; v += scale.step) {
    svg.append(
      s('line', { class: v ? 'gridline' : 'baseline', x1: PAD.left, x2: PAD.left + view.plot, y1: y(v), y2: y(v), 'shape-rendering': 'crispEdges' }),
      s('text', { x: PAD.left - 8, y: y(v) + 4, 'text-anchor': 'end' }, scale.label(v)));
  }
  const span = view.end - view.start;
  const step = TIME_STEPS.find(k => span / k <= view.plot / 62) || Math.ceil(span / 86400 / 6) * 86400;
  for (let t = Math.ceil(view.start / step) * step; t <= view.end + 1e-6; t += step) {
    const px = view.x(t);
    svg.append(s('text', { x: Math.min(px, view.width - textWidth(clock(t)) / 2), y: bottom + 16, 'text-anchor': 'middle' }, clock(t)));
  }
  svg.append(...drawMarks(view, bottom).flat().filter(Boolean));
  const drawn = []; // [program, element]
  for (const w of who) {
    const { line, dots, band } = paths(view, w.series[metric], y, (g, v) => lift(metric, who, w, g, v));
    for (const [name, d] of [['band', band], ['line', line], ['line lone', dots]]) {
      if (d) drawn.push([w, s('path', { class: name, d, color: w.color })]);
    }
  }
  svg.append(...drawn.map(([, el]) => el));
  const cross = s('line', { class: 'cross', y1: PAD.top, y2: bottom, visibility: 'hidden' });
  const dots = who.map(w => s('circle', { class: 'dot', r: 4, color: w.color, visibility: 'hidden' }));
  svg.append(cross, ...dots);
  charts.push({ metric, who, y, cross, dots, drawn });

  svg.addEventListener('pointermove', e => point(e, metric));
  svg.addEventListener('pointerdown', e => point(e, metric));
  svg.addEventListener('pointerleave', e => { if (e.pointerType !== 'touch') hover(null); });
  // Tapping another chart moves the focus after it has shown its values: keep them.
  svg.addEventListener('blur', e => { if (!e.relatedTarget || !e.relatedTarget.closest('svg')) hover(null); });
  svg.addEventListener('keydown', e => {
    const last = view.mids.length - 1;
    const now = hovered === null ? (e.key === 'ArrowLeft' ? last + 1 : -1) : hovered;
    const jump = e.shiftKey ? 10 : 1;
    const to = { ArrowLeft: now - jump, ArrowRight: now + jump, Home: 0, End: last }[e.key];
    if (e.key === 'Escape') hover(null);
    if (to === undefined || last < 0) return;
    e.preventDefault();
    const g = Math.min(last, Math.max(0, to));
    const box = svg.getBoundingClientRect();
    hover(g);
    showTip({ clientX: box.left + view.x(view.mids[g]) / view.width * box.width, clientY: box.top + 20 }, ...momentTip(metric, g));
    document.getElementById('live').textContent = document.getElementById('tip').innerText;
  });
  return h('figure', { class: 'card' }, head, svg);
}

/** Fades all lines but those of `who`, which others may cover; null ends that. */
function emphasize(who) {
  for (const c of charts) {
    const on = c.who.includes(who);
    for (const [w, el] of c.drawn) el.classList.toggle('faded', on && w !== who);
  }
}

let hovered = null; // index of the sample group under the crosshair
/** Moves the crosshair of every chart to group `g`, or hides it. */
function hover(g) {
  if (g === null) hideTip();
  if (g === hovered) return;
  hovered = g;
  for (const c of charts) {
    c.cross.setAttribute('visibility', g === null ? 'hidden' : 'visible');
    if (g !== null) {
      const px = view.x(view.mids[g]);
      c.cross.setAttribute('x1', px);
      c.cross.setAttribute('x2', px);
      c.dots.forEach((dot, i) => {
        const v = groupValue(view, c.who[i].series[c.metric], g);
        dot.setAttribute('visibility', v ? 'visible' : 'hidden');
        if (v) { dot.setAttribute('cx', px); dot.setAttribute('cy', c.y(v.avg) - lift(c.metric, c.who, c.who[i], g, v)); }
      });
    } else {
      for (const dot of c.dots) dot.setAttribute('visibility', 'hidden');
    }
  }
}

/** Handles the pointer over a chart: snaps to the nearest sample. */
function point(e, metric) {
  const box = e.currentTarget.getBoundingClientRect();
  const t = view.time((e.clientX - box.left) / box.width * view.width);
  const { mids } = view;
  let g = lowerBound(mids, t);
  if (g > 0 && (g === mids.length || t - mids[g - 1] < mids[g] - t)) g--;
  if (!mids.length) return;
  // Inside a pause there is nothing to snap to.
  const reach = Math.max(3 * DATA.interval, 2 * view.size * DATA.interval, 6 / view.plot * (view.end - view.start));
  if (Math.abs(mids[g] - t) > reach && t > view.start && t < view.end) {
    hover(null);
    showTip(e, h('p', {}, `${clock(t)} · ${T.noData}`));
    return;
  }
  hover(g);
  showTip(e, ...momentTip(metric, g));
}

/** Tooltip content: every visible program at this moment, and the stretch it is in. */
function momentTip(metric, g) {
  const a = view.starts[g], b = view.starts[g + 1] - 1;
  const digits = DATA.interval < 1 ? 1 : 0;
  const when = view.size > 1 && b > a ? `${clock(DATA.t[a] - DATA.dt[a], digits)}–${clock(DATA.t[b], digits)}` : clock(DATA.t[a], digits);
  const inside = SEGMENTS.findIndex(sg => view.mids[g] >= sg.start && view.mids[g] < sg.end);
  const who = lines(metric);
  return [
    h('p', {}, `${T.metrics[metric][0]}, ${when}`),
    inside >= 0 && h('p', {}, segmentName(inside)),
    tipRows(who.map(w => {
      const v = groupValue(view, w.series[metric], g);
      return [w, v ? show(metric, v.avg) : absent(w, [a, b + 1]), w.name, v && view.size > 1 && `${T.max} ${show(metric, v.max)}`];
    })),
  ].filter(Boolean);
}

/** Programs and system that have a line in the charts of `metric`. */
function lines(metric) {
  const apps = shownApps().filter(a => a.series[metric]);
  const measured = APPS.some(a => a.series[metric]);
  const system = SERIES.system[metric] && (state.system || (!measured && shownApps().length > 0));
  return [...(system ? [SYSTEM] : []), ...apps];
}

function timeCharts(total) {
  const wide = state.print ? total : document.documentElement.clientWidth;
  const grid = (cols, className, children) => {
    const el = h('div', { class: `grid ${className}` }, children);
    el.style.setProperty('--cols', cols);
    return el;
  };
  // Card padding and borders; must match the style sheet.
  const inner = state.print ? 22 : wide <= 760 ? 26 : 34, gap = state.print ? 8 : 14;
  const cols = !state.separate ? (total >= 780 || state.print ? 2 : 1)
    : state.print ? 2 : Math.max(1, Math.min(3, Math.floor(total / 330), Math.max(1, shownApps().length)));
  view = makeView(Math.max(160, Math.floor((total - gap * (cols - 1)) / cols) - inner));
  charts = [];
  hovered = null;

  // Metrics without data get one line per reason instead of empty charts.
  const missing = new Map();
  for (const metric of CHARTS.filter(m => !lines(m).length)) {
    missing.set(reason(metric), [...(missing.get(reason(metric)) || []), T.metrics[metric][0]]);
  }
  const parts = CHARTS.filter(m => lines(m).length).map(metric => {
    const who = lines(metric);
    const programs = who.filter(w => w !== SYSTEM);
    const title = metricTitle(metric);
    let max = 0;
    for (const w of who) {
      const data = w.series[metric];
      for (let i = view.from; i < view.to; i++) if (data[i] > max) max = data[i];
    }
    const withSystem = who.includes(SYSTEM);
    const note = [
      !programs.length && shownApps().length > 0 && reason(metric),
      !programs.length && T.systemInstead,
      withSystem && metric === 'mem' && T.systemMem,
      withSystem && programs.length > 0 && ALL_IO && /^disk/.test(metric) && T.systemDisk,
    ].filter(Boolean).join(' ');
    if (state.separate && programs.length) {
      return [metric, title, programs.map(app => {
        const st = app.stat(current().stats)[metric];
        return chart(metric, who.filter(w => w === app || w === SYSTEM), max, 110,
          h('figcaption', { class: 'chart-head' }, h('h3', {}, key(app), nameTag(app),
              // On paper a chart can be on another page than the heading of its metric.
              state.print && h('span', { class: 'of' }, `· ${T.metrics[metric][0]}`)),
            h('span', { class: 'sub' }, st ? `${T.avg} ${show(metric, st.avg)} · ${T.max} ${show(metric, st.max)}` : absent(app))));
      }), note];
    }
    return [metric, null, chart(metric, who, max, 150, h('figcaption', {},
      h('div', { class: 'chart-head' }, h('h3', {}, h('span', {}, title))),
      note && h('p', { class: 'sub' }, note),
      h('div', { class: 'legend' }, who.map(w => h('span', {}, key(w), nameTag(w))))))];
  });

  const single = parts.filter(p => !p[1]).map(p => p[2]);
  const content = [
    parts.filter(p => p[1]).map(([, title, figures, note]) => h('div', { class: 'metric' },
      h('h3', {}, title, note && h('div', { class: 'sub' }, note)), grid(cols, 'separate', figures))),
    single.length > 0 && h('div', { class: 'metric' }, grid(cols, 'together', single)),
  ];
  const pauses = PAUSES.filter(p => p.end > view.start && p.start < view.end);
  return h('section', {},
    sectionHead(`${T.overTime}${stretchSuffix()}`, !state.print && T.overText, view.size > 1 && T.dense,
      pauses.length > 0 && T.paused(pauses.slice(0, 5).map(range).join(', '), Math.max(0, pauses.length - 5))),
    marksList(), content,
    [...missing].map(([why, names]) => h('p', { class: 'missing' }, h('b', {}, names.join(', ')), h('br'), why)));
}

function marksList() {
  if (!DATA.marks.length) return null;
  return [!state.print && h('p', { class: 'sub' }, T.marksText), h('ol', { class: 'marks' }, DATA.marks.map((m, i) => {
    const seg = SEGMENTS.findIndex((_, n) => markNumber(n) === i + 1);
    return h('li', {}, h('button', {
      type: 'button', 'aria-pressed': String(seg === state.segment), 'data-mark': i,
      onclick: () => {
        choose(seg === state.segment ? -1 : seg);
        document.querySelector(`[data-mark="${i}"]`).focus();
      },
    }, h('b', {}, i + 1), h('time', {}, clock(m.t)), h('span', {}, markLabel(m.label, i + 1))));
  }))];
}

// ---------------------------------------------------------------- tooltip

/** Rows of [line key or null, value, name, extra]. */
const tipRows = rows => h('table', {}, rows.map(([who, value, name, extra]) => h('tr', {},
  h('td', {}, who && key(who)), h('td', {}, h('b', {}, value)), h('td', { class: 'name' }, name), extra && h('td', { class: 'name' }, extra))));

function showTip(e, ...content) {
  const tip = document.getElementById('tip');
  tip.replaceChildren(...content);
  tip.hidden = false;
  let x = e.clientX, y = e.clientY;
  if (x === undefined) { // keyboard focus
    const box = e.currentTarget.getBoundingClientRect();
    x = box.left + 80; y = box.bottom - 10;
  }
  const { offsetWidth: w, offsetHeight: height } = tip;
  const left = x + 16 + w > innerWidth - 8 ? x - 16 - w : x + 16;
  const top = Math.min(y + 14, innerHeight - height - 8);
  tip.style.transform = `translate(${Math.max(8, left)}px, ${Math.max(8, top)}px)`;
}
const hideTip = () => { document.getElementById('tip').hidden = true; };

// ---------------------------------------------------------------- tables

function table(stats, title) {
  const groups = Object.entries(COLUMNS), columns = groups.flatMap(g => g[1]);
  const head = h('thead', {},
    h('tr', {}, h('th', { class: 'who', rowspan: 2, scope: 'col' }, T.program), h('td', { class: 'stat', rowspan: 2 }),
      groups.map(([g, keys]) => h('th', keys.length > 1 ? { colspan: keys.length, scope: 'colgroup' } : { rowspan: 2, scope: 'col' }, T.groups[g]))),
    h('tr', {}, groups.filter(g => g[1].length > 1).flatMap(g => g[1].map(k => h('th', { scope: 'col' }, T.columns[k])))));
  const body = [...shownApps(), SYSTEM, OWN].map(who => {
    const st = who.stat(stats), n = Math.max(0, ...columns.filter(k => st[k]).map(k => st[k].n));
    const share = stats.samples ? n / stats.samples : 0;
    const name = (rows, note) => h('th', { class: 'who', scope: 'rowgroup', rowspan: rows },
      h('div', {}, who.color && key(who), nameTag(who)), note && h('small', {}, note));
    if (!n) return h('tbody', {}, h('tr', {}, name(1), h('td', { colspan: columns.length + 1, class: 'why' }, `— ${stats.samples ? T.notRunning : T.noSamples}`)));
    return h('tbody', {}, ['avg', 'p95', 'max'].map((k, row) => h('tr', { class: k },
      row === 0 && name(3, share < 0.98 && T.dataFor(`${num(Math.max(1, Math.floor(share * 100)))}%`)),
      h('th', { class: 'stat', scope: 'row' }, T[k]),
      columns.map(c => h('td', {}, show(c, st[c] && st[c][k]))))));
  });
  return h('div', { class: 'table-wrap', tabindex: 0, role: 'region', 'aria-label': title },
    h('table', {}, h('caption', { class: 'hidden-text' }, title), head, body));
}

function tables() {
  const missing = [!caps.gpu && T.noGpu, !caps.app_network && T.noNet, ALL_IO && T.systemRow].filter(Boolean);
  const folds = SEGMENTS.map((sg, i) => {
    const title = segmentName(i), open = state.print || state.open.has(i) || i === state.segment;
    const fold = h('details', { class: `card${i === state.segment ? ' selected' : ''}`, open },
      h('summary', {}, h('h3', {}, title), h('span', { class: 'sub' }, `${range(sg)} · ${duration(sg.end - sg.start)}`)),
      open && table(sg.stats, title));
    // Folded tables are built when they are opened: there can be dozens.
    fold.addEventListener('toggle', () => {
      if (state.print || !fold.isConnected) return;
      if (fold.open) state.open.add(i); else state.open.delete(i);
      if (fold.open && fold.children.length < 2) fold.append(table(sg.stats, title));
    });
    return fold;
  });
  const setAll = open => () => folds.forEach(f => { f.open = open; });
  return h('section', {},
    sectionHead(T.tables, T.tablesText, ...missing), h('p', { class: 'sub scroll-hint' }, T.scroll),
    h('div', { class: 'card' }, h('h3', {}, `${T.whole} · ${duration(DATA.duration)}`), table(DATA.stats, T.whole)),
    folds.length > 0 && [
      h('div', { class: 'tools' }, h('h3', {}, T.stretches), h('span', {},
        h('button', { type: 'button', class: 'link', onclick: setAll(true) }, T.openAll), ' ',
        h('button', { type: 'button', class: 'link', onclick: setAll(false) }, T.closeAll))),
      folds]);
}

// ---------------------------------------------------------------- own load, footer

function ownLoad() {
  const st = OWN.stat(current().stats);
  // Two decimals, so that the number and the 1% limit in the text cannot disagree.
  const text = (metric, v) => metric === 'cpu' && v >= 0.005 ? `${num(v, 2)}%` : show(metric, v);
  const tile = (title, metric, k) => h('div', { class: 'card tile' }, h('span', { class: 'sub' }, title), h('strong', {}, text(metric, st[metric] && st[metric][k])));
  const high = st.cpu && st.cpu.avg >= 1.005;
  return h('section', {},
    sectionHead(`${T.ownTitle}${stretchSuffix()}`, st.cpu && !high && T.ownOk),
    h('div', { class: 'tiles' }, tile(T.cpuAvg, 'cpu', 'avg'), tile(T.cpuMax, 'cpu', 'max'), tile(T.memMax, 'mem', 'max'),
      tile(ALL_IO ? T.ioAvg : T.diskAvg, 'disk_write', 'avg')),
    high && notice('warn', `${text('cpu', st.cpu.avg)}.`, T.ownHigh));
}

function footer() {
  const sys = DATA.system;
  const list = rows => h('dl', {}, rows.map(([name, ...values]) => [h('dt', {}, name), h('dd', {}, values.flatMap((v, i) => i ? [h('br'), v] : [v]))]));
  const gpus = sys.gpus.map(g => [g.name, g.vram > 0 && bytes(g.vram), g.driver && `${T.driver} ${g.driver}`].filter(Boolean).join(', '));
  return h('footer', {}, h('h2', {}, T.about), h('div', { class: 'columns' },
    h('div', {},
      h('h3', {}, T.computer),
      list([
        [T.date, startDate()], [T.duration, duration(DATA.duration)], [T.os, sys.os || '—'], [T.cpuName, sys.cpu || '—'],
        [T.cores, `${sys.cores || '—'} / ${sys.threads || '—'}`], [T.gpuName, ...(gpus.length ? gpus : ['—'])],
        [T.ram, sys.ram ? bytes(sys.ram) : '—'], [T.tool, DATA.version], [T.interval, `${num(DATA.interval, 2, false)}\u00a0${T.s}`],
      ]),
      h('h3', {}, T.counted),
      list(APPS.map(a => [h('span', {}, a.name), a.images.map(i => `${i.name} × ${i.max}`).join(', ') || `— ${T.neverRan}`])),
      h('p', { class: 'sub' }, T.countedText)),
    h('div', {}, h('h3', {}, T.how), h('ul', { class: 'notes' }, T.notes().map(n => h('li', {}, n))))));
}

// ---------------------------------------------------------------- rendering

const PRINT_WIDTH = 690; // A4 without margins, in CSS pixels
const app = document.getElementById('app');
const content = h('main', {});
let drawnWidth = 0; // width of #app at the last redraw

/** Redraws everything below the filters. */
function update() {
  hideTip();
  const style = getComputedStyle(app);
  drawnWidth = app.clientWidth;
  const width = state.print ? PRINT_WIDTH : drawnWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
  content.replaceChildren(...[compare(), COUNT > 0 && timeCharts(width), tables(), ownLoad(), footer()].filter(Boolean));
}

/** Draws the page from scratch, for example in another language. */
function render() {
  T = TEXT[state.lang];
  // The same in all charts, so that their crosshairs line up.
  PAD.left = Math.max(62, Math.ceil(textWidth(`${num(0.25, 2)} ${T.units.MB}${T.units.perSecond}`)) + 12);
  document.documentElement.lang = state.lang;
  document.title = `${DATA.simulated ? `${T.demo} ` : ''}${APPS.map(a => a.name).join(', ')} · plux-bench`;
  app.replaceChildren(...header().filter(Boolean), controls(), content,
    h('div', { id: 'tip', hidden: true }), h('div', { id: 'live', class: 'hidden-text', 'aria-live': 'polite' }));
  update();
}

render();
let pending = 0;
addEventListener('resize', () => {
  cancelAnimationFrame(pending);
  pending = requestAnimationFrame(() => {
    if (!state.print && app.clientWidth !== drawnWidth) update();
  });
});
addEventListener('scroll', hideTip, { passive: true });
document.addEventListener('pointerdown', e => { if (!e.target.closest('svg, .bar')) hover(null); });
addEventListener('beforeprint', () => { state.print = true; update(); });
addEventListener('afterprint', () => { state.print = false; update(); });
})();
