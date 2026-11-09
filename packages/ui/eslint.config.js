import js from '@eslint/js';
import tseslint from 'typescript-eslint';

// Only the TypeScript is linted by eslint (no Svelte plugin is a dependency); the components are checked by svelte-check.
export default tseslint.config(
  { ignores: ['dist/', 'src/generated/', 'node_modules/', '**/*.svelte'] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    files: ['scripts/**/*.mjs'],
    languageOptions: { globals: { process: 'readonly', console: 'readonly' } },
  },
  {
    rules: {
      '@typescript-eslint/no-explicit-any': 'error',
      '@typescript-eslint/consistent-type-imports': 'error',
    },
  },
);
