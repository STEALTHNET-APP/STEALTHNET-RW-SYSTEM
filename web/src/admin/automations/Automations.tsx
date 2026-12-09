import { Route, Routes } from 'react-router';
import { Journal } from './Journal';
import { RuleDetail } from './RuleDetail';
import { RuleList } from './RuleList';
import { Templates } from './Templates';
import '../form.css';
import '../pages/bot.css';
import '../home/phone.css';
import '../promo/promo.css';
import '../broadcast/broadcast.css';
import './automations.css';

export function Automations() {
  return (
    <Routes>
      <Route index element={<RuleList />} />
      <Route path="templates" element={<Templates />} />
      <Route path="journal" element={<Journal />} />
      <Route path="rules/:id" element={<RuleDetail />} />
    </Routes>
  );
}
