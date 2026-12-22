export type Problem = { file: string; place?: string; text: string };

export type Rejection = { archive: string; problems: Problem[]; total: number };

function isProblem(value: unknown): value is Problem {
  const item = value as Partial<Problem> | null;
  return typeof item?.file === 'string' && typeof item.text === 'string';
}

export function rejectionOf(details: Record<string, unknown>, archive: string): Rejection | null {
  const problems = Array.isArray(details.problems) ? details.problems.filter(isProblem) : [];
  if (!problems.length) {
    return null;
  }
  return { archive, problems, total: typeof details.total === 'number' ? details.total : problems.length };
}
