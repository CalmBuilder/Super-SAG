import {copyFileSync, mkdirSync} from 'node:fs';
import {join} from 'node:path';

export function copyCliNotices(root, packageDir) {
  const destination = join(packageDir, 'licenses');
  mkdirSync(destination, {recursive: true});
  copyFileSync(join(root, 'core/vendor/libchm/LICENSE'), join(destination, 'LIBCHM.txt'));
}
