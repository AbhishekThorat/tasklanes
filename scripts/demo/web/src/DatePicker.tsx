import { useState } from 'react';
import { formatDay } from './format';

export function parseDate(value: string): Date {
  return new Date(value);
}

export function DatePicker({ value, onChange }: { value: string; onChange: (d: Date) => void }) {
  const [open, setOpen] = useState(false);
  const day = parseDate(value);
  return (
    <button className="date-picker" onClick={() => setOpen(!open)}>
      {formatDay(day)}
    </button>
  );
}
