import { execFileSync } from 'node:child_process';
import { cp, readFile, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const source = fileURLToPath(new URL('../../showcase/', import.meta.url));
const output = fileURLToPath(new URL('../public/showcase/', import.meta.url));
execFileSync(
    'python3',
    [fileURLToPath(new URL('../../tools/showcase.py', import.meta.url)), 'validate'],
    {
        stdio: 'inherit',
    },
);

await rm(output, { recursive: true, force: true });
await cp(source, output, {
    recursive: true,
    filter: (entry) => !path.basename(entry).startsWith('.'),
});
await writeFile(path.join(output, '..', '.nojekyll'), '');
const fontLicenses = await Promise.all(
    ['jersey-10', 'vt323'].map(
        async (font) =>
            `${font}\n${await readFile(new URL(`../node_modules/@fontsource/${font}/LICENSE`, import.meta.url), 'utf8')}`,
    ),
);
await writeFile(path.join(output, '..', 'font-licenses.txt'), fontLicenses.join('\n\n'));
