import { Fragment, type ReactNode } from 'react';
import type { TgNode } from '../lib/tgMarkup';
import { footerNodes, footerText, type Text } from './landingModel';

function render(nodes: TgNode[], prefix: string): ReactNode[] {
  return nodes.map((node, index) => {
    const key = `${prefix}.${index}`;
    if (typeof node === 'string') {
      return <Fragment key={key}>{node}</Fragment>;
    }
    const inner = render(node.children, key);
    switch (node.tag) {
      case 'b':
        return <strong key={key}>{inner}</strong>;
      case 'i':
        return <em key={key}>{inner}</em>;
      case 'u':
        return <u key={key}>{inner}</u>;
      case 's':
        return <s key={key}>{inner}</s>;
      case 'a':
        return (
          <a key={key} href={node.href}>
            {inner}
          </a>
        );
      default:
        return <Fragment key={key}>{inner}</Fragment>;
    }
  });
}

export function FooterLine({ text, brand, year }: { text: Text; brand: string; year: number }) {
  const line = footerText(text, brand, year);
  if (!line.trim()) {
    return null;
  }
  return <span className="ld-foot-text">{text === null || text === undefined ? line : render(footerNodes(line), 'f')}</span>;
}
