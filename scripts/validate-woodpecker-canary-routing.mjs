import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { parseAllDocuments } from 'yaml';

// Operator preflight only; it does not intercept Woodpecker or change the Wrapper.
export function validateCanaryWorkflow(workflow) {
  const expected = { 'atlas-canary': 'native-v1', platform: 'linux/arm64', backend: 'kubernetes' };
  const labels = workflow?.labels;
  if (!labels || Object.entries(expected).some(([key, value]) => labels[key] !== value)) {
    throw new Error('Every rendered canary workflow must explicitly select atlas-canary=native-v1, linux/arm64 and kubernetes.');
  }
  if (Object.keys(labels).some(key => !Object.hasOwn(expected, key))) {
    throw new Error('Unexpected workflow selector; review it before scheduling. repo/org-id are supplied by the server.');
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const files = process.argv.slice(2);
    if (!files.length) throw new Error('Pass every rendered canary workflow YAML file; never a Kubernetes manifest.');
    for (const file of files) {
      const docs = parseAllDocuments(readFileSync(file, 'utf8'));
      if (!docs.length) throw new Error('No workflow found.');
      for (const doc of docs) {
        if (doc.errors.length) throw new Error('Invalid YAML.');
        validateCanaryWorkflow(doc.toJS());
      }
    }
    console.log(`Routing selectors checked in ${files.length} file(s). Images, content and effective server configuration still require review.`);
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
